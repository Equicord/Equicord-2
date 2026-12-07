const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const TABS_KEY = "ChannelTabs_openTabs";

interface TabEntry {
    channelId: string;
    guildId: string | null;
    name: string;
}

let openTabs: TabEntry[] = [];
let selectedTab: string | undefined;
let tabBarOpen = false;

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
    bookmarks: { type: OptionType.CUSTOM, description: "Saved bookmarks per account", default: {}, hidden: true },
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
            return { type: "text", text: `Shortcuts: New=${settings.store.newTabKeybind} | Close=${settings.store.closeTabKeybind}`, color: "muted" };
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
            return { type: "text", text: "Tab animations configured.", color: "muted" };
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

function visitTab(tab: TabEntry) {
    if (!native.openExternal) {
        native.showToast?.("Opening a Discord link is unavailable on this build.", "warning");
        return;
    }
    native.openExternal(`discord://-/channels/${tab.guildId ?? "@me"}/${tab.channelId}`);
    selectedTab = tab.channelId;
    updateBar();
}

function closeTab(channelId: string) {
    openTabs = openTabs.filter(tab => tab.channelId !== channelId);
    if (selectedTab === channelId) selectedTab = undefined;
    persistTabs();
}

function tabBarNode(includeControls: boolean): Equicord.UiNode {
    const children: Equicord.UiNode[] = openTabs.map((tab, index) => {
        const label = settings.store.showTabNumbers ? `${index + 1}. ${tab.name}` : tab.name;
        return {
            type: "button", id: `tab-${tab.channelId}`, label,
            action: `visit:${tab.channelId}`,
            variant: tab.channelId === selectedTab ? "primary" : "secondary",
        };
    });
    if (includeControls) {
        children.push(
            { type: "button", id: "add-tab", label: "Add Current", action: "add" },
            { type: "button", id: "hide-tab-bar", label: "Hide Tabs", action: "hide" },
        );
    } else if (selectedTab) {
        children.push({ type: "button", id: "close-tab", label: "Close Selected Tab", action: "close" });
    }
    return { type: "row", gap: 4, wrap: true, children };
}

function updateBar() {
    ui.headerBar.update("channel-tabs-bar", { node: tabBarOpen ? tabBarNode(true) : null });
}

function handleTabAction(action: string, channelId?: string) {
    if (action === "hide") {
        tabBarOpen = false;
    } else if (action === "add" && channelId) {
        openChannelTab(channelId);
        selectedTab = channelId;
    } else if (action === "close" && selectedTab) {
        closeTab(selectedTab);
    } else if (action.startsWith("visit:")) {
        const tab = openTabs.find(entry => entry.channelId === action.slice(6));
        if (tab) visitTab(tab);
    }
    updateBar();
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
        const saved = await dataStore.get<TabEntry[]>(TABS_KEY);
        if (Array.isArray(saved)) openTabs = saved;
        cleanups.push(
            ui.headerBar.add("channel-tabs-bar", {
                icon: "icons/PanelOpen.svg",
                label: "Channel Tabs",
                onClick({ action, channelId }) {
                    if (action) {
                        handleTabAction(action, channelId);
                    } else {
                        if (channelId && openTabs.some(tab => tab.channelId === channelId)) selectedTab = channelId;
                        tabBarOpen = true;
                        updateBar();
                    }
                },
            }),
            ui.contextMenus.add("channel-context", {
                icon: "icons/ChannelListPlus.svg",
                id: "vc-open-in-new-tab",
                label: "Open in New Tab",
                onClick(event) {
                    const cid = event.channelId || "";
                    if (!cid) {
                        native.showToast?.("Select a channel to open in a new tab.", "warning");
                        return;
                    }
                    const { entry, added } = openChannelTab(cid);
                    if (settings.store.openInNewTabAutoSwitch) visitTab(entry);
                    native.showToast?.(
                        added
                            ? `Opened tab for #${entry.name} (${openTabs.length} open).`
                            : `Tab #${entry.name} is already open (${openTabs.length} open).`,
                        added ? "success" : "info",
                    );
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        tabBarOpen = false;
        selectedTab = undefined;
    },

    commands: [
        {
            name: "tab",
            description: "Open, switch, close, or list saved channel tabs",
            usage: "/tab <open|switch|close|list> [channelId]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const cid = ctx.args[1] || ctx.channelId;
                if (sub === "open") {
                    const { entry } = openChannelTab(cid);
                    messages.sendBotMessage(ctx.channelId, `Opened tab for #${entry.name} (${openTabs.length} open).`);
                } else if (sub === "switch") {
                    const tab = openTabs.find(entry => entry.channelId === cid);
                    if (!tab) return { reply: `No saved tab for channel ${cid}.` };
                    visitTab(tab);
                } else if (sub === "close") {
                    closeTab(cid);
                    messages.sendBotMessage(ctx.channelId, `Closed tab ${cid} (${openTabs.length} remaining).`);
                } else {
                    const lines = openTabs.map((t, i) => `${i + 1}. #${t.name} (https://discord.com/channels/${t.guildId || "@me"}/${t.channelId})`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? `Channel Tabs:\n${lines.join("\n")}` : "No open channel tabs.");
                }
                return { cancel: true };
            },
        },
    ],
});
