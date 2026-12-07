const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const TABS_KEY = "ChannelTabs_openTabs";

interface TabEntry {
    channelId: string;
    guildId: string | null;
    name: string;
}

interface BookmarkEntry {
    channelId: string;
    guildId: string | null;
    name: string;
}

let openTabs: TabEntry[] = [];
let selectedTab: string | undefined;
let tabBarOpen = false;

const ANIMATION_KEYS = [
    { key: "animationHover", label: "Tab Hover Effects (lift + scale)" },
    { key: "animationSelection", label: "Selected Tab Lift Animation" },
    { key: "animationDragDrop", label: "Tab Drag & Drop (ghost + reorder)" },
    { key: "animationEnterExit", label: "Tab Enter/Exit Slides (creation + closing)" },
    { key: "animationIconPop", label: "Icon Pop on Selection" },
    { key: "animationCloseRotation", label: "Close Button Rotation" },
    { key: "animationPlusPulse", label: "Plus Button Pulse" },
    { key: "animationMentionGlow", label: "Mention Badge Glow" },
    { key: "animationCompactExpand", label: "Compact Mode Expansion" },
    { key: "animationSelectedBorder", label: "Selected Tab Accent Border" },
    { key: "animationSelectedBackground", label: "Selected Tab Background Color" },
    { key: "animationTabShadows", label: "Tab Shadow Effects" },
    { key: "animationTabPositioning", label: "Tab Repositioning" },
    { key: "animationResizeHandle", label: "Resize Handle Fade" },
    { key: "animationQuestsActive", label: "Active Quests Gradient" },
] as const;

const settings = definePluginSettings({
    onStartup: {
        type: OptionType.SELECT,
        description: "On startup",
        options: [
            { label: "Do nothing (open on the friends tab)", value: "nothing", default: true },
            { label: "Remember tabs from last session", value: "remember" },
            { label: "Open on a specific set of tabs", value: "preset" },
        ],
    },
    tabSet: {
        type: OptionType.COMPONENT,
        description: "Channel tabs preview",
        render: () => tabBarNode(false),
        onAction(action, value) {
            handleTabAction(action, value);
        },
    },
    bookmarks: { type: OptionType.CUSTOM, description: "Saved bookmarks per account", default: {} as Record<string, BookmarkEntry[]>, hidden: true },
    showStatusIndicators: { description: "Show status indicators for DM's", type: OptionType.BOOLEAN, default: true },
    showBookmarkBar: { description: "", type: OptionType.BOOLEAN, default: true },
    bookmarkNotificationDot: { description: "Show notification dot for bookmarks", type: OptionType.BOOLEAN, default: true },
    persistUnreadCountFallback: { description: "Persist unread badge fallbacks across reloads for tabs and bookmarks", type: OptionType.BOOLEAN, default: true, restartNeeded: false },
    widerTabsAndBookmarks: { description: "Extend the length of tabs and bookmarks for larger monitors", type: OptionType.BOOLEAN, default: false, restartNeeded: false },
    tabWidthScale: { type: OptionType.NUMBER, description: "Tab width scale (percentage) - adjustable by dragging tab edges", default: 100, hidden: true, restartNeeded: false },
    tabHeightScale: { type: OptionType.NUMBER, description: "Tab height scale (percentage).", default: 100, restartNeeded: false },
    renderAllTabs: { type: OptionType.BOOLEAN, description: "Keep all tabs cached in memory for faster switching (caches scroll position and state)", default: false, restartNeeded: false },
    switchToExistingTab: { type: OptionType.BOOLEAN, description: "Switch to tab if it already exists for the channel you're navigating to", default: false, restartNeeded: false },
    createNewTabIfNotExists: { type: OptionType.BOOLEAN, description: "Create a new tab if one doesn't exist for the channel you're navigating to", default: false, restartNeeded: false },
    enableRapidNavigation: { type: OptionType.BOOLEAN, description: "Enable rapid navigation behavior - quickly navigating between channels will replace the current tab instead of creating new ones", default: false, restartNeeded: false },
    rapidNavigationThreshold: { type: OptionType.SLIDER, description: "Time window (in seconds) for rapid navigation. Within this time, new channels replace the current tab instead of creating new ones.", markers: [1, 2, 3, 5, 10, 20, 30, 40, 50, 60], default: 3 },
    tabBarPosition: {
        type: OptionType.SELECT,
        description: "Where to show the tab bar.",
        options: [
            { label: "Top", value: "top", default: true },
            { label: "Bottom", value: "bottom" },
        ],
        restartNeeded: true,
    },
    enableNumberKeySwitching: { type: OptionType.BOOLEAN, description: "Enable number keys (1-9) to switch tabs", default: true, restartNeeded: false },
    numberKeySwitchCount: { type: OptionType.SLIDER, description: "Number of tabs accessible via number keys (1-9)", markers: [1, 2, 3, 4, 5, 6, 7, 8, 9], default: 3 },
    enableCloseTabShortcut: { type: OptionType.BOOLEAN, description: "Enable close tab keyboard shortcut", default: true, restartNeeded: false },
    enableNewTabShortcut: { type: OptionType.BOOLEAN, description: "Enable new tab keyboard shortcut", default: true, restartNeeded: false },
    enableTabCycleShortcut: { type: OptionType.BOOLEAN, description: "Enable tab cycling keyboard shortcut", default: true, restartNeeded: false },
    keybindsSection: {
        type: OptionType.COMPONENT,
        description: "Keybind settings",
        render(): Equicord.UiNode {
            return {
                type: "card",
                gap: 6,
                padding: 8,
                bordered: true,
                children: [
                    { type: "heading", title: "Keybind Settings", description: "Configure tab keyboard shortcuts." },
                    { type: "input", id: "kb-new", value: settings.store.newTabKeybind, placeholder: "CTRL+T", action: "kb:new" },
                    { type: "input", id: "kb-close", value: settings.store.closeTabKeybind, placeholder: "CTRL+W", action: "kb:close" },
                    { type: "input", id: "kb-next", value: settings.store.cycleTabForwardKeybind, placeholder: "CTRL+TAB", action: "kb:next" },
                    { type: "input", id: "kb-prev", value: settings.store.cycleTabBackwardKeybind, placeholder: "CTRL+SHIFT+TAB", action: "kb:prev" },
                ],
            };
        },
        onAction(action, value) {
            const cleaned = (value ?? "").trim().toUpperCase();
            if (!cleaned) return;
            if (action === "kb:new") settings.store.newTabKeybind = cleaned;
            else if (action === "kb:close") settings.store.closeTabKeybind = cleaned;
            else if (action === "kb:next") settings.store.cycleTabForwardKeybind = cleaned;
            else if (action === "kb:prev") settings.store.cycleTabBackwardKeybind = cleaned;
        },
    },
    closeTabKeybind: { type: OptionType.STRING, description: "Keyboard shortcut to close the current tab", default: "CTRL+W", hidden: true },
    newTabKeybind: { type: OptionType.STRING, description: "Keyboard shortcut to open a new tab", default: "CTRL+T", hidden: true },
    cycleTabForwardKeybind: { type: OptionType.STRING, description: "Keyboard shortcut to cycle to the next tab", default: "CTRL+TAB", hidden: true },
    cycleTabBackwardKeybind: { type: OptionType.STRING, description: "Keyboard shortcut to cycle to the previous tab", default: "CTRL+SHIFT+TAB", hidden: true },
    showTabNumbers: { type: OptionType.BOOLEAN, description: "Show numbered badges on tabs to indicate keyboard shortcuts", default: false, restartNeeded: false },
    tabNumberPosition: {
        type: OptionType.SELECT,
        description: "Where to display the numbered badge on tabs",
        options: [
            { label: "Left side (before icon)", value: "left", default: true },
            { label: "Right side (after content)", value: "right" },
        ],
        restartNeeded: false,
    },
    animations: {
        type: OptionType.COMPONENT,
        description: "Animation settings",
        render(): Equicord.UiNode {
            return {
                type: "card",
                gap: 6,
                padding: 8,
                bordered: true,
                children: [
                    { type: "heading", title: "Animation Controls", description: "Enable or disable specific animations for channel tabs." },
                    ...ANIMATION_KEYS.map(({ key, label }) => ({
                        type: "switch" as const,
                        id: `anim-${key}`,
                        label,
                        value: Boolean(settings.store[key]),
                        action: `anim:${key}`,
                    })),
                ],
            };
        },
        onAction(action, value) {
            if (!action.startsWith("anim:")) return;
            const key = action.slice(5) as (typeof ANIMATION_KEYS)[number]["key"];
            if (ANIMATION_KEYS.some(item => item.key === key)) {
                settings.store[key] = value === "true" || value === "1" ? true : value === "false" || value === "0" ? false : !settings.store[key];
            }
        },
    },
    animationHover: { type: OptionType.BOOLEAN, description: "Enable hover lift and scale effects", default: true, hidden: true },
    animationSelection: { type: OptionType.BOOLEAN, description: "Enable selection animations (border glow, lift)", default: true, hidden: true },
    animationDragDrop: { type: OptionType.BOOLEAN, description: "Enable drag and drop ghost effects", default: true, hidden: true },
    animationEnterExit: { type: OptionType.BOOLEAN, description: "Enable tab creation/closing slide animations", default: true, hidden: true },
    animationIconPop: { type: OptionType.BOOLEAN, description: "Enable icon scale-up animation on selection", default: true, hidden: true },
    animationCloseRotation: { type: OptionType.BOOLEAN, description: "Enable rotation animation for close buttons", default: true, hidden: true },
    animationPlusPulse: { type: OptionType.BOOLEAN, description: "Enable pulse animation for plus button", default: true, hidden: true },
    animationMentionGlow: { type: OptionType.BOOLEAN, description: "Enable pulsing red glow for mentions", default: true, hidden: true },
    animationCompactExpand: { type: OptionType.BOOLEAN, description: "Enable smooth expansion for compact tabs", default: true, hidden: true },
    animationSelectedBorder: { type: OptionType.BOOLEAN, description: "Enable border and glow styling for selected tabs", default: true, hidden: true },
    animationSelectedBackground: { type: OptionType.BOOLEAN, description: "Enable background color change for selected tabs", default: true, hidden: true },
    animationTabShadows: { type: OptionType.BOOLEAN, description: "Enable shadow effects on tabs", default: true, hidden: true },
    animationTabPositioning: { type: OptionType.BOOLEAN, description: "Enable smooth transitions when tabs move positions", default: true, hidden: true },
    animationResizeHandle: { type: OptionType.BOOLEAN, description: "Enable fade animation for resize handle", default: true, hidden: true },
    animationQuestsActive: { type: OptionType.BOOLEAN, description: "Enable gradient animations on Quests tab when quests are actively running", default: true, hidden: true },
    compactAutoExpandSelected: { type: OptionType.BOOLEAN, description: "Automatically expand compact tabs when selected to show the full channel name", default: true, restartNeeded: false },
    compactAutoExpandOnHover: { type: OptionType.BOOLEAN, description: "Automatically expand compact tabs on hover to show the full channel name", default: true, restartNeeded: false },
    openInNewTabAutoSwitch: { type: OptionType.BOOLEAN, description: "Automatically switch to new tabs opened from 'Open in New Tab' context menu", default: true, restartNeeded: false },
    bookmarksIndependentFromTabs: { type: OptionType.BOOLEAN, description: "Bookmarks navigate independently without affecting the active tabs bar", default: true, restartNeeded: false },
    showResizeHandle: { type: OptionType.BOOLEAN, description: "Show resize handle when hovering over tabs to adjust tab width", default: true, restartNeeded: false },
    openNewTabsInCompactMode: { type: OptionType.BOOLEAN, description: "Open all newly created tabs in compact mode by default", default: false, restartNeeded: false },
    newTabButtonBehavior: { type: OptionType.BOOLEAN, description: "New tab (+) button follows tabs instead of staying pinned to the right", default: true, restartNeeded: false },
    oneTabPerServer: { type: OptionType.BOOLEAN, description: "Limit to one tab per server, so opening a new channel in that server will use the existing tab.", default: false, restartNeeded: false },
    maxOpenTabs: { type: OptionType.SLIDER, description: "Maximum number of open tabs (0 = unlimited)", markers: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20], default: 0 },
});

const cleanups: (() => void)[] = [];

function accountKey(): string {
    return String(stores.me()?.id ?? "default");
}

function getBookmarks(): BookmarkEntry[] {
    const all = settings.store.bookmarks;
    const list = all && typeof all === "object" ? all[accountKey()] : undefined;
    return Array.isArray(list) ? list : [];
}

function toggleBookmark(cid: string): { entry: BookmarkEntry; added: boolean; } {
    const ch = stores.channel(cid);
    const guildId = ch?.guild_id ? String(ch.guild_id) : null;
    const name = ch?.name ? String(ch.name) : cid;
    const key = accountKey();
    const all = (settings.store.bookmarks && typeof settings.store.bookmarks === "object")
        ? { ...settings.store.bookmarks }
        : {};
    const current = getBookmarks();
    const exists = current.some(b => b.channelId === cid);
    const entry: BookmarkEntry = { channelId: cid, guildId, name };
    all[key] = exists ? current.filter(b => b.channelId !== cid) : [...current, entry];
    settings.store.bookmarks = all;
    updateBar();
    return { entry, added: !exists };
}

function openChannelTab(cid: string): { entry: TabEntry; added: boolean; } {
    const ch = stores.channel(cid);
    const guildId = ch?.guild_id ? String(ch.guild_id) : null;
    const name = ch?.name ? String(ch.name) : cid;
    const existing = openTabs.find(t => t.channelId === cid);
    if (existing) return { entry: existing, added: false };

    if (settings.store.oneTabPerServer && guildId) {
        openTabs = openTabs.filter(t => t.guildId !== guildId);
    }
    const entry: TabEntry = { channelId: cid, guildId, name };
    openTabs.push(entry);
    const max = Number(settings.store.maxOpenTabs ?? 0);
    if (max > 0 && openTabs.length > max) openTabs = openTabs.slice(-max);
    persistTabs();
    return { entry, added: true };
}

function persistTabs() {
    const snapshot = openTabs.map(tab => ({ ...tab }));
    void dataStore.set(TABS_KEY, snapshot).catch(error => equicord.log.warn("Could not save channel tabs", error));
    updateBar();
}

function visitTab(tab: TabEntry | BookmarkEntry, updateSelection = true) {
    if (!native.openExternal) {
        native.showToast?.("Opening a Discord link is unavailable on this build.", "warning");
        return;
    }
    native.openExternal(`discord://-/channels/${tab.guildId ?? "@me"}/${tab.channelId}`);
    if (updateSelection) selectedTab = tab.channelId;
    updateBar();
}

function closeTab(channelId: string) {
    openTabs = openTabs.filter(tab => tab.channelId !== channelId);
    if (selectedTab === channelId) selectedTab = openTabs[openTabs.length - 1]?.channelId;
    persistTabs();
}

function formatTabLabel(tab: TabEntry, index: number): string {
    if (!settings.store.showTabNumbers) return tab.name;
    return settings.store.tabNumberPosition === "right"
        ? `${tab.name} (${index + 1})`
        : `${index + 1}. ${tab.name}`;
}

function tabBarNode(includeControls: boolean): Equicord.UiNode {
    const tabButtons: Equicord.UiNode[] = openTabs.length
        ? openTabs.map((tab, index) => ({
            type: "button",
            id: `tab-${tab.channelId}`,
            label: formatTabLabel(tab, index),
            action: `visit:${tab.channelId}`,
            variant: tab.channelId === selectedTab ? "primary" : "secondary",
            size: "small",
        }))
        : [{ type: "text", text: "No open channel tabs.", color: "muted", size: 12 }];

    if (includeControls) {
        tabButtons.push(
            { type: "button", id: "add-tab", label: "Add Current", icon: "icons/PlusSmall.svg", action: "add", size: "small" },
        );
        if (selectedTab) {
            tabButtons.push(
                { type: "button", id: "close-tab", label: "Close", icon: "icons/XSmall.svg", action: "close", variant: "danger_secondary", size: "small" },
            );
        }
        tabButtons.push(
            { type: "button", id: "bookmark-tab", label: "Bookmark", icon: "icons/Star.svg", action: "bookmark", size: "small" },
            { type: "button", id: "hide-tab-bar", label: "Hide", action: "hide", size: "small" },
        );
    } else if (selectedTab) {
        tabButtons.push({ type: "button", id: "close-tab", label: "Close Selected Tab", icon: "icons/XSmall.svg", action: "close", variant: "danger_secondary", size: "small" });
    }

    const rows: Equicord.UiNode[] = [{ type: "row", gap: 4, wrap: true, children: tabButtons }];
    if (settings.store.showBookmarkBar) {
        const bookmarks = getBookmarks();
        if (bookmarks.length) {
            rows.push({
                type: "row",
                gap: 4,
                wrap: true,
                children: bookmarks.map(bm => ({
                    type: "button" as const,
                    id: `bm-${bm.channelId}`,
                    icon: "icons/Star.svg",
                    label: bm.name,
                    action: `visitbm:${bm.channelId}`,
                    variant: "secondary" as const,
                    size: "small" as const,
                })),
            });
        }
    }

    return rows.length === 1 ? rows[0] : { type: "stack", gap: 4, children: rows };
}

function updateBar() {
    ui.headerBar.update("channel-tabs-bar", {
        active: tabBarOpen,
        node: tabBarOpen ? tabBarNode(true) : undefined,
    });
}

function handleTabAction(action: string, channelId?: string) {
    if (action === "hide") {
        tabBarOpen = false;
    } else if (action === "add" && channelId) {
        openChannelTab(channelId);
        selectedTab = channelId;
    } else if (action === "close" && selectedTab) {
        closeTab(selectedTab);
    } else if (action === "bookmark" && (channelId || selectedTab)) {
        const target = channelId || selectedTab!;
        const { entry, added } = toggleBookmark(target);
        native.showToast?.(`${added ? "Bookmarked" : "Removed bookmark for"} #${entry.name}.`, "info");
    } else if (action.startsWith("visit:")) {
        const tab = openTabs.find(entry => entry.channelId === action.slice(6));
        if (tab) visitTab(tab, true);
    } else if (action.startsWith("visitbm:")) {
        const bm = getBookmarks().find(entry => entry.channelId === action.slice(8));
        if (bm) visitTab(bm, !settings.store.bookmarksIndependentFromTabs);
    }
    updateBar();
}

function openFromContext(event: Equicord.UiClickEvent): void {
    const cid = event.channelId || "";
    if (!cid) {
        native.showToast?.("Select a channel to open in a new tab.", "warning");
        return;
    }
    const { entry, added } = openChannelTab(cid);
    if (settings.store.openInNewTabAutoSwitch) visitTab(entry, true);
    native.showToast?.(
        added
            ? `Opened tab for #${entry.name} (${openTabs.length} open).`
            : `Tab #${entry.name} is already open (${openTabs.length} open).`,
        added ? "success" : "info",
    );
}

definePlugin({
    name: "ChannelTabs",
    description: "Group your commonly visited channels in tabs, like a browser",
    tags: ["Appearance", "Customisation", "Organisation", "Servers"],
    authors: [
        { name: "sunnie", id: "406028027768733696" },
        { name: "TheKodeToad", id: "706152404072267788" },
        { name: "keifufu", id: "469588398110146590" },
        { name: "Nickyux", id: "427146305651998721" },
        { name: "DiabeloDEV", id: "1231342375465390100" },
        { name: "justjxke", id: "852558183087472640" },
        { name: "Key", id: "1230319937155760131" },
    ],
    settings,

    async start() {
        if (settings.store.onStartup === "remember" || settings.store.onStartup === "preset") {
            const saved = await dataStore.get<TabEntry[]>(TABS_KEY);
            if (Array.isArray(saved)) openTabs = saved;
        } else {
            openTabs = [];
        }

        const menuTargets = ["channel-context", "channel-mention-context", "gdm-context", "user-context"] as const;
        cleanups.push(
            ui.headerBar.add("channel-tabs-bar", {
                icon: "icons/PanelOpen.svg",
                label: "Channel Tabs",
                tooltip: "Channel Tabs",
                active: tabBarOpen,
                onClick({ action, channelId }) {
                    if (action) {
                        handleTabAction(action, channelId);
                    } else {
                        if (channelId && openTabs.some(tab => tab.channelId === channelId)) selectedTab = channelId;
                        tabBarOpen = !tabBarOpen;
                        updateBar();
                    }
                },
            }),
            ...menuTargets.map(navId =>
                ui.contextMenus.add(navId, {
                    icon: "icons/ChannelListPlus.svg",
                    id: "open-link-in-tab",
                    label: "Open in New Tab",
                    onClick: openFromContext,
                }),
            ),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        tabBarOpen = false;
        selectedTab = undefined;
        openTabs = [];
    },

    commands: [
        {
            name: "tab",
            description: "Open, switch, close, bookmark, or list saved channel tabs",
            usage: "/tab <open|switch|close|bookmark|list> [channelId]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const cid = ctx.args[1] || ctx.channelId;
                if (sub === "open") {
                    const { entry } = openChannelTab(cid);
                    messages.sendBotMessage(ctx.channelId, `Opened tab for #${entry.name} (${openTabs.length} open).`);
                } else if (sub === "switch") {
                    const tab = openTabs.find(entry => entry.channelId === cid);
                    if (!tab) return { reply: `No saved tab for channel ${cid}.` };
                    visitTab(tab, true);
                } else if (sub === "close") {
                    closeTab(cid);
                    messages.sendBotMessage(ctx.channelId, `Closed tab ${cid} (${openTabs.length} remaining).`);
                } else if (sub === "bookmark") {
                    const { entry, added } = toggleBookmark(cid);
                    messages.sendBotMessage(ctx.channelId, `${added ? "Bookmarked" : "Removed bookmark for"} #${entry.name}.`);
                } else {
                    const lines = openTabs.map((t, i) => `${i + 1}. #${t.name} (https://discord.com/channels/${t.guildId || "@me"}/${t.channelId})`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? `Channel Tabs:\n${lines.join("\n")}` : "No open channel tabs.");
                }
                return { cancel: true };
            },
        },
    ],
});
