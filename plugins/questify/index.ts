const { OptionType, definePlugin, definePluginSettings, ui, messages, RestAPI, native, notifications } = equicord;

const DEFAULT_QUEST_TILE_UNCLAIMED_COLOR = 2842239;
const DEFAULT_QUEST_TILE_CLAIMED_COLOR = 6105983;
const DEFAULT_QUEST_TILE_IGNORED_COLOR = 8334124;
const DEFAULT_QUEST_TILE_EXPIRED_COLOR = 2368553;

let searchQuery = "";
let removeBtn: (() => void) | null = null;
let fetchTimer: number | null = null;
const knownQuestIds = new Set<string>();
const notifiedCompletedQuests = new Set<string>();
let initialFetchDone = false;

function getIgnoredSet(): Set<string> {
    const raw = settings.store.ignoredQuestIDs;
    if (Array.isArray(raw)) return new Set(raw.map(String));
    if (raw && typeof raw === "object" && Array.isArray((raw as any).questIDs)) {
        return new Set((raw as any).questIDs.map(String));
    }
    return new Set();
}

function addIgnoredId(questId: string): void {
    const set = getIgnoredSet();
    set.add(questId);
    settings.store.ignoredQuestIDs = { questIDs: Array.from(set) };
}

function parseTerms(raw: string): string[] {
    return (raw || "")
        .split(",")
        .map(s => s.trim().toLowerCase())
        .filter(Boolean);
}

function matchesTerms(quest: any, terms: string[]): boolean {
    if (!terms.length) return false;
    const haystack = [
        quest?.config?.messages?.quest_name,
        quest?.config?.messages?.game_title,
        quest?.config?.application?.name,
        quest?.id,
    ]
        .filter(Boolean)
        .join(" ")
        .toLowerCase();
    return terms.some(term => haystack.includes(term));
}

function syncQuestButton(unclaimedCount?: number): void {
    const count = unclaimedCount ?? (Number(settings.store.questButtonBadgeCount) || 0);
    const display = String(settings.store.questButtonDisplay || "always");
    const shouldShow =
        !settings.store.disableQuestsEverything &&
        display !== "never" &&
        (display !== "unclaimed" || count > 0);

    if (!shouldShow) {
        removeBtn?.();
        removeBtn = null;
        return;
    }

    const indicator = String(settings.store.questButtonIndicator || "both");
    const showBadge = count > 0 && (indicator === "badge" || indicator === "both");
    const meta = {
        icon: "icons/Quests.svg",
        label: showBadge ? `Quests · ${count}` : "Quests",
        tooltip: count > 0 ? `Quests (${count} unclaimed)` : "Quests",
        active: count > 0,
        color: (count > 0 ? "brand" : "default") as "brand" | "default",
        showLabel: showBadge,
    };

    if (!removeBtn) {
        removeBtn = ui.serverList.add("questify-button", {
            ...meta,
            onClick() {
                void fetchQuestsAndRenderModal();
            },
        });
    } else {
        ui.serverList.update("questify-button", meta);
    }
}

function restartPollTimer(): void {
    if (fetchTimer !== null) {
        clearInterval(fetchTimer);
        fetchTimer = null;
    }
    if (settings.store.disableQuestsEverything) return;
    const intervalSec = Math.max(60, Number(settings.store.questFetchInterval) || 2700);
    fetchTimer = setInterval(() => {
        void pollQuests();
    }, intervalSec * 1000);
}

const settings = definePluginSettings({
    migrationVersion: { type: OptionType.NUMBER, description: "The current migration version of the settings.", default: 2, hidden: true },
    acknowledgedNotices: { type: OptionType.CUSTOM, description: "One-time notices that the user has acknowledged.", default: {}, hidden: true },
    settingsSearch: {
        type: OptionType.COMPONENT,
        description: "Search Questify settings.",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    {
                        type: "input",
                        id: "questify-search",
                        value: searchQuery,
                        placeholder: "Filter Questify settings...",
                        action: "search",
                    },
                    {
                        type: "text",
                        text: searchQuery
                            ? `Filtering sections matching "${searchQuery}".`
                            : "Questify manages Discord Quests visibility, notifications, sorting, and server-list button.",
                        color: "muted",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "search") searchQuery = value ?? "";
        },
    },
    questFeatures: {
        type: OptionType.COMPONENT,
        description: "Select which Quest features to disable.",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "switch", id: "q-all", label: "Disable all Quest features", value: Boolean(settings.store.disableQuestsEverything), action: "toggle-all" },
                    { type: "switch", id: "q-banner", label: "Disable sponsored banner on Quests page", value: Boolean(settings.store.disableSponsoredBanner), action: "toggle-banner" },
                    { type: "switch", id: "q-promo", label: "Disable account panel Quest promo popup", value: Boolean(settings.store.disableAccountPanelPromo), action: "toggle-promo" },
                    { type: "switch", id: "q-progress", label: "Disable account panel Quest progress", value: Boolean(settings.store.disableAccountPanelQuestProgress), action: "toggle-progress" },
                    { type: "switch", id: "q-badges", label: "Disable Quest & Orbs profile badges", value: Boolean(settings.store.disableOrbsAndQuestsBadges), action: "toggle-badges" },
                    { type: "switch", id: "q-friends", label: "Disable Friends List Quest promo", value: Boolean(settings.store.disableFriendsListPromo), action: "toggle-friends" },
                    { type: "switch", id: "q-members", label: "Disable Members List Quest promo", value: Boolean(settings.store.disableMembersListPromo), action: "toggle-members" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "toggle-all") {
                settings.store.disableQuestsEverything = !settings.store.disableQuestsEverything;
                syncQuestButton();
                restartPollTimer();
            } else if (action === "toggle-banner") settings.store.disableSponsoredBanner = !settings.store.disableSponsoredBanner;
            else if (action === "toggle-promo") settings.store.disableAccountPanelPromo = !settings.store.disableAccountPanelPromo;
            else if (action === "toggle-progress") settings.store.disableAccountPanelQuestProgress = !settings.store.disableAccountPanelQuestProgress;
            else if (action === "toggle-badges") settings.store.disableOrbsAndQuestsBadges = !settings.store.disableOrbsAndQuestsBadges;
            else if (action === "toggle-friends") settings.store.disableFriendsListPromo = !settings.store.disableFriendsListPromo;
            else if (action === "toggle-members") settings.store.disableMembersListPromo = !settings.store.disableMembersListPromo;
        },
    },
    disableQuestsEverything: { type: OptionType.BOOLEAN, description: "Disable all Quest features.", default: false, restartNeeded: true, hidden: true },
    disableSponsoredBanner: { type: OptionType.BOOLEAN, description: "Disable the sponsored banner on the Quest page.", default: false, hidden: true },
    disableAccountPanelPromo: { type: OptionType.BOOLEAN, description: "Disable the promoted Quest popup above your account panel.", default: true, hidden: true },
    disableAccountPanelQuestProgress: { type: OptionType.BOOLEAN, description: "Disable active and completed Quest progress above your account panel.", default: false, restartNeeded: true, hidden: true },
    disableOrbsAndQuestsBadges: { type: OptionType.BOOLEAN, description: "Disable the Quest badge on user profiles.", default: false, restartNeeded: true, hidden: true },
    disableFriendsListPromo: { type: OptionType.BOOLEAN, description: "Disable the promotion of Quests for games played by friends.", default: true, restartNeeded: true, hidden: true },
    disableMembersListPromo: { type: OptionType.BOOLEAN, description: "Disable the actively playing icon in members list items.", default: true, restartNeeded: true, hidden: true },
    allowChangingDangerousSettings: { type: OptionType.BOOLEAN, description: "Allow changing dangerous settings.", default: false, hidden: true },
    resumeInterruptedQuests: { type: OptionType.BOOLEAN, description: "Resume auto-completing Quests after a reload or restart.", default: false, restartNeeded: true, hidden: true },
    makeMobileVideoQuestsDesktopCompatible: { type: OptionType.BOOLEAN, description: "Make mobile-only Video Quests compatible with desktop.", default: false, restartNeeded: true, hidden: true },
    hideNonAutoCompletableQuests: { type: OptionType.BOOLEAN, description: "Hide incomplete Quests without a supported and enabled auto-complete task.", default: false, hidden: true },
    autoEnrollQuests: { type: OptionType.BOOLEAN, description: "Automatically enroll in eligible available Quests on successful fetches while Discord is running.", default: false, hidden: true },
    autoCompleteQuests: { type: OptionType.BOOLEAN, description: "Automatically enroll in and complete eligible available Quests with supported and enabled task types on successful fetches while Discord is running.", default: false, hidden: true },
    staggerSequentialAutoCompletes: { type: OptionType.BOOLEAN, description: "Stagger sequentially auto-completing Quests with 5s-3m delays.", default: true, hidden: true },
    autoCompleteQuestsSimultaneously: { type: OptionType.BOOLEAN, description: "Simultaneously auto-complete Quests rather than sequentially.", default: false, restartNeeded: true, hidden: true },
    completeVideoQuestsQuicker: { type: OptionType.BOOLEAN, description: "Use Discord's progress leeway and elapsed enrollment time for Video Quest auto-completion.", default: false, restartNeeded: true, hidden: true },
    preventVideoQuestsPausing: { type: OptionType.BOOLEAN, description: "Prevent pausing the video when the Quest modal loses focus.", default: false, restartNeeded: true, hidden: true },
    autoCompleteQuestCombinations: { type: OptionType.CUSTOM, description: "Which reward and task combinations to auto-complete.", default: [], restartNeeded: true, hidden: true },
    questRelevancy: {
        type: OptionType.COMPONENT,
        description: "Filter which Quests are eligible for various Questify settings.",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Quest Relevancy Filters", description: "Comma-separated terms to mute or hide matching Quests." },
                    { type: "input", id: "q-mute-terms", value: settings.store.preventNotificationTerms || "", placeholder: "Mute notification terms (comma-separated)", action: "set-mute-terms" },
                    { type: "input", id: "q-hide-terms", value: settings.store.hiddenQuestTerms || "", placeholder: "Hidden quest terms (comma-separated)", action: "set-hide-terms" },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-mute-terms") settings.store.preventNotificationTerms = value ?? "";
            else if (action === "set-hide-terms") settings.store.hiddenQuestTerms = value ?? "";
        },
    },
    preventNotificationCombinations: { type: OptionType.CUSTOM, description: "Reward and task combinations ignored by Quest Button visibility, badge count, and new Quest alerts.", default: [], hidden: true },
    preventNotificationTerms: { type: OptionType.STRING, description: "Comma-separated terms ignored by Quest Button visibility, badge count, and new Quest alerts.", default: "", hidden: true },
    hiddenQuestCombinations: { type: OptionType.CUSTOM, description: "Reward and task combinations hidden from the Quests page and ignored by all Questify settings.", default: [], hidden: true },
    hiddenQuestTerms: { type: OptionType.STRING, description: "Comma-separated terms hidden from the Quests page and ignored by all Questify settings.", default: "", hidden: true },
    questButton: {
        type: OptionType.COMPONENT,
        description: "Customize the Quest button in the server list.",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Quest Button", description: "Configure the server list Quest button." },
                    {
                        type: "select",
                        id: "q-btn-display",
                        value: String(settings.store.questButtonDisplay || "always"),
                        options: [
                            { label: "Always show", value: "always" },
                            { label: "Only when unclaimed Quests exist", value: "unclaimed" },
                            { label: "Never show", value: "never" },
                        ],
                        action: "set-display",
                    },
                    {
                        type: "select",
                        id: "q-btn-indicator",
                        value: String(settings.store.questButtonIndicator || "both"),
                        options: [
                            { label: "Pill & Badge", value: "both" },
                            { label: "Badge only", value: "badge" },
                            { label: "Pill only", value: "pill" },
                            { label: "None", value: "none" },
                        ],
                        action: "set-indicator",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-display" && value) {
                settings.store.questButtonDisplay = value;
                syncQuestButton();
            } else if (action === "set-indicator" && value) {
                settings.store.questButtonIndicator = value;
                syncQuestButton();
            }
        },
    },
    questButtonDisplay: { type: OptionType.CUSTOM, description: "Which display type to use for the Quest button in the server list.", default: "always" as string, restartNeeded: true, hidden: true },
    questButtonIndicator: { type: OptionType.CUSTOM, description: "Which display type to use for the unclaimed indicator on the Quest button in the server list.", default: "both" as string, hidden: true },
    questButtonBadgeCount: { type: OptionType.NUMBER, description: "The current number of relevant unclaimed Quests.", default: 0, hidden: true },
    questButtonBadgeColor: { type: OptionType.NUMBER, description: "The color of the Quest button badge in the server list.", default: DEFAULT_QUEST_TILE_UNCLAIMED_COLOR, hidden: true },
    questButtonLeftClickAction: { type: OptionType.CUSTOM, description: "The action to perform when left-clicking the Quest button in the server list.", default: "open-quests", hidden: true },
    questButtonMiddleClickAction: { type: OptionType.CUSTOM, description: "The action to perform when middle-clicking the Quest button in the server list.", default: "plugin-settings", hidden: true },
    questButtonRightClickAction: { type: OptionType.CUSTOM, description: "The action to perform when right-clicking the Quest button in the server list.", default: "context-menu", hidden: true },
    questNotifications: {
        type: OptionType.COMPONENT,
        description: "Configure Quest completed and new Quest detected notifications.",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Quest Notifications" },
                    { type: "switch", id: "q-notif-complete", label: "Notify when a Quest completes", value: Boolean(settings.store.notifyOnQuestComplete), action: "toggle-complete" },
                    { type: "switch", id: "q-notif-new", label: "Notify when new Quests are detected", value: Boolean(settings.store.notifyOnNewQuests), action: "toggle-new" },
                    { type: "switch", id: "q-notif-excl", label: "Notify on new excluded Quests", value: Boolean(settings.store.notifyOnNewExcludedQuests), action: "toggle-excl" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "toggle-complete") settings.store.notifyOnQuestComplete = !settings.store.notifyOnQuestComplete;
            else if (action === "toggle-new") settings.store.notifyOnNewQuests = !settings.store.notifyOnNewQuests;
            else if (action === "toggle-excl") settings.store.notifyOnNewExcludedQuests = !settings.store.notifyOnNewExcludedQuests;
        },
    },
    notifyOnQuestComplete: { type: OptionType.BOOLEAN, description: "Show a notification when a Quest is completed.", default: true, hidden: true },
    notifyOnNewQuests: { type: OptionType.BOOLEAN, description: "Show a notification when new Quests are detected.", default: true, hidden: true },
    notifyOnNewExcludedQuests: { type: OptionType.BOOLEAN, description: "Show a notification when new excluded Quests are detected.", default: false, hidden: true },
    questCompletedAlertSound: { type: OptionType.CUSTOM, description: "The sound to play when a Quest is completed.", default: "bop_message1", hidden: true },
    questCompletedAlertVolume: { type: OptionType.NUMBER, description: "The volume for the Quest completed alert sound.", default: 100, hidden: true },
    questFetchInterval: { type: OptionType.NUMBER, description: "The interval in seconds to fetch Quests from Discord.", default: 2700, hidden: true },
    newQuestAlertSound: { type: OptionType.CUSTOM, description: "The sound to play when new Quests are detected.", default: "discodo", hidden: true },
    newQuestAlertVolume: { type: OptionType.NUMBER, description: "The volume for the new Quest alert sound.", default: 100, hidden: true },
    newExcludedQuestAlertSound: { type: OptionType.CUSTOM, description: "The sound to play when new excluded Quests are detected.", default: null, hidden: true },
    newExcludedQuestAlertVolume: { type: OptionType.NUMBER, description: "The volume for the new excluded Quest alert sound.", default: 100, hidden: true },
    questTiles: {
        type: OptionType.COMPONENT,
        description: "Customize the appearance of Quest tiles in the Quests page.",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Quest Tiles" },
                    {
                        type: "select",
                        id: "q-tile-gradient",
                        value: settings.store.questTileGradient || "intense",
                        options: [
                            { label: "Intense", value: "intense" },
                            { label: "Default", value: "default" },
                            { label: "Black", value: "black" },
                            { label: "Hide", value: "hide" },
                        ],
                        action: "set-gradient",
                    },
                    { type: "switch", id: "q-tile-preload", label: "Preload Quest tile assets", value: Boolean(settings.store.questTilePreload), action: "toggle-preload" },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-gradient" && value) settings.store.questTileGradient = value;
            else if (action === "toggle-preload") settings.store.questTilePreload = !settings.store.questTilePreload;
        },
    },
    questTileUnclaimedColor: { type: OptionType.CUSTOM, description: "The color of unclaimed Quest tiles in the Quests page.", default: { enabled: true, color: DEFAULT_QUEST_TILE_UNCLAIMED_COLOR }, hidden: true },
    questTileClaimedColor: { type: OptionType.CUSTOM, description: "The color of claimed Quest tiles in the Quests page.", default: { enabled: true, color: DEFAULT_QUEST_TILE_CLAIMED_COLOR }, hidden: true },
    questTileIgnoredColor: { type: OptionType.CUSTOM, description: "The color of ignored Quest tiles in the Quests page.", default: { enabled: true, color: DEFAULT_QUEST_TILE_IGNORED_COLOR }, hidden: true },
    questTileExpiredColor: { type: OptionType.CUSTOM, description: "The color of expired Quest tiles in the Quests page.", default: { enabled: true, color: DEFAULT_QUEST_TILE_EXPIRED_COLOR }, hidden: true },
    questTileGradient: { type: OptionType.STRING, description: "Style of the gradient used in the Quest tiles.", default: "intense", hidden: true },
    questTilePreload: { type: OptionType.BOOLEAN, description: "Attempt to preload the assets for the Quest tiles.", default: true, hidden: true },
    reorderQuests: {
        type: OptionType.COMPONENT,
        description: "Sort Quests by their status.",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Quest Ordering" },
                    {
                        type: "select",
                        id: "q-unclaimed-sort",
                        value: settings.store.unclaimedSubsort || "Expiring ASC",
                        options: [
                            { label: "Expiring Soonest", value: "Expiring ASC" },
                            { label: "Expiring Latest", value: "Expiring DESC" },
                            { label: "Most Recent", value: "Recent DESC" },
                            { label: "Oldest First", value: "Recent ASC" },
                        ],
                        action: "set-unclaimed-sort",
                    },
                    { type: "switch", id: "q-rem-sort", label: "Remember last Quests page sort", value: Boolean(settings.store.rememberQuestPageSort), action: "toggle-rem-sort" },
                    { type: "switch", id: "q-rem-filter", label: "Remember last Quests page filters", value: Boolean(settings.store.rememberQuestPageFilters), action: "toggle-rem-filter" },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-unclaimed-sort" && value) settings.store.unclaimedSubsort = value;
            else if (action === "toggle-rem-sort") settings.store.rememberQuestPageSort = !settings.store.rememberQuestPageSort;
            else if (action === "toggle-rem-filter") settings.store.rememberQuestPageFilters = !settings.store.rememberQuestPageFilters;
        },
    },
    questOrder: { type: OptionType.CUSTOM, description: "Sort order for Quest status groups.", default: ["UNCLAIMED", "CLAIMED", "IGNORED", "EXPIRED"], hidden: true },
    hiddenQuestStatuses: { type: OptionType.CUSTOM, description: "Quest status groups to hide.", default: [], hidden: true },
    unclaimedSubsort: { type: OptionType.STRING, description: "Subsort method for unclaimed Quests.", default: "Expiring ASC", hidden: true },
    claimedSubsort: { type: OptionType.STRING, description: "Subsort method for claimed Quests.", default: "Claimed DESC", hidden: true },
    ignoredSubsort: { type: OptionType.STRING, description: "Subsort method for ignored Quests.", default: "Recent DESC", hidden: true },
    expiredSubsort: { type: OptionType.STRING, description: "Subsort method for expired Quests.", default: "Expiring DESC", hidden: true },
    isOnQuestsPage: { type: OptionType.BOOLEAN, description: "Whether the user is currently on the Quests page.", default: false, hidden: true },
    rememberQuestPageSort: { type: OptionType.BOOLEAN, description: "Remember the last used sort on the Quests page.", default: true, hidden: true },
    rememberQuestPageFilters: { type: OptionType.BOOLEAN, description: "Remember the last used filters on the Quests page.", default: true, hidden: true },
    lastQuestPageSort: { type: OptionType.STRING, description: "Remember the last used sort on the Quests page.", default: "questify", hidden: true },
    lastQuestPageFilters: { type: OptionType.CUSTOM, description: "Remember the last used filters on the Quests page.", default: {}, hidden: true },
    ignoredQuestIDs: { type: OptionType.CUSTOM, description: "An array of Quest IDs that are ignored.", default: { questIDs: [] as string[] }, hidden: true },
    resumeQuestIDs: { type: OptionType.CUSTOM, description: "An array of Quest IDs that are being or are queued to be auto-completed in the background.", default: {}, hidden: true },
});

function formatQuestsList(rawQuests: any[], checkNew: boolean = false): { count: number; lines: string[]; } {
    const ignored = getIgnoredSet();
    const hiddenTerms = parseTerms(settings.store.hiddenQuestTerms);
    const muteTerms = parseTerms(settings.store.preventNotificationTerms);

    const list = rawQuests.filter(q => !ignored.has(String(q?.id ?? "")) && !matchesTerms(q, hiddenTerms));
    const newlyDetected: any[] = [];
    for (const q of list) {
        const id = String(q?.id ?? "");
        if (!id) continue;
        if (checkNew && initialFetchDone && !knownQuestIds.has(id) && !matchesTerms(q, muteTerms)) {
            newlyDetected.push(q);
        }
        knownQuestIds.add(id);
    }
    initialFetchDone = true;

    if (newlyDetected.length > 0 && settings.store.notifyOnNewQuests) {
        const firstName = newlyDetected[0]?.config?.messages?.quest_name || newlyDetected[0]?.id || "Unknown";
        notifications.show({
            title: newlyDetected.length === 1 ? "New Quest Detected!" : "New Quests Detected!",
            body: newlyDetected.length === 1
                ? `The ${firstName} Quest is now available.`
                : `${newlyDetected.length} new Quests are now available.`,
        });
    }

    const unclaimed = list.filter(quest => {
        if (matchesTerms(quest, muteTerms)) return false;
        const status = quest?.user_status;
        const expiry = Date.parse(quest?.config?.expires_at || "");
        return !status?.claimed_at && (status?.completed_at || !Number.isFinite(expiry) || expiry > Date.now());
    }).length;
    settings.store.questButtonBadgeCount = unclaimed;
    syncQuestButton(unclaimed);

    const lines = list.slice(0, 12).map(q => {
        const name = q?.config?.messages?.quest_name || q?.id || "Unknown Quest";
        const status = q?.user_status?.claimed_at
            ? "Claimed"
            : q?.user_status?.completed_at
                ? "Completed"
                : q?.user_status?.enrolled_at
                    ? "Enrolled"
                    : "Available";
        return `• ${name} [${status}]`;
    });
    return { count: list.length, lines };
}

async function pollQuests(): Promise<void> {
    if (settings.store.disableQuestsEverything) return;
    try {
        const res = await RestAPI.get<{ quests?: any[] }>("/quests/@me");
        if (Array.isArray(res.body?.quests)) {
            formatQuestsList(res.body.quests, true);
        }
    } catch {
        // Ignore background poll failure
    }
}

async function fetchQuestsAndRenderModal(): Promise<void> {
    try {
        const res = await RestAPI.get<any>("/quests/@me");
        const raw: any[] = Array.isArray(res.body?.quests) ? res.body.quests : [];
        const { count, lines } = formatQuestsList(raw, false);
        if (!lines.length) {
            native.showToast?.("Questify: no active Quests available.", "info");
            return;
        }
        ui.modals.alert(`Active Discord Quests (${count})`, lines.join("\n"));
    } catch {
        native.showToast?.("Questify: failed to fetch quests.", "danger");
    }
}

definePlugin({
    name: "Questify",
    description: "Enhance specific Quest features, disable annoyances, or completely remove Quests.",
    tags: ["Appearance", "Customisation", "Privacy", "Utility"],
    authors: [{ name: "Etorix", id: "94597845868355584" }],
    settings,

    start() {
        syncQuestButton();
        restartPollTimer();
    },

    onBeforeRestRequest(request) {
        if (settings.store.disableQuestsEverything && /\/quests(?:\/|$)/.test(request.url)) {
            return { cancel: true };
        }
    },

    gateway: {
        QUESTS_USER_STATUS_UPDATE(data: any) {
            if (settings.store.disableQuestsEverything) return;
            const userStatus = data?.user_status ?? data?.userStatus;
            const questId = String(userStatus?.quest_id ?? userStatus?.questId ?? "");
            const claimedAt = Boolean(userStatus?.claimed_at ?? userStatus?.claimedAt);
            const completedAtStr = userStatus?.completed_at ?? userStatus?.completedAt;
            const completedRecently = completedAtStr
                ? Date.now() - Date.parse(completedAtStr) <= 5000
                : false;

            if (questId && completedRecently && !claimedAt && !notifiedCompletedQuests.has(questId)) {
                notifiedCompletedQuests.add(questId);
                if (settings.store.notifyOnQuestComplete) {
                    notifications.show({
                        title: "Quest Completed!",
                        body: `Quest ${questId} has been completed and is ready to claim.`,
                    });
                }
            }

            void pollQuests();
        },
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
        if (fetchTimer !== null) {
            clearInterval(fetchTimer);
            fetchTimer = null;
        }
        knownQuestIds.clear();
        notifiedCompletedQuests.clear();
        initialFetchDone = false;
    },

    commands: [
        {
            name: "quests",
            description: "Fetch your current Discord Quests or ignore a Quest ID",
            usage: "/quests [ignore <questId>]",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (sub === "ignore" && ctx.args[1]) {
                    addIgnoredId(ctx.args[1]);
                    messages.sendBotMessage(ctx.channelId, `Questify: ignored quest ${ctx.args[1]}.`);
                    return { cancel: true };
                }
                void RestAPI.get<any>("/quests/@me")
                    .then(res => {
                        const raw: any[] = Array.isArray(res.body?.quests) ? res.body.quests : [];
                        const { count, lines } = formatQuestsList(raw, false);
                        messages.sendBotMessage(
                            ctx.channelId,
                            lines.length ? `Active Quests (${count}):\n${lines.join("\n")}` : "No active Quests returned.",
                        );
                    })
                    .catch(() => messages.sendBotMessage(ctx.channelId, "Questify: failed to fetch quests."));
                return { cancel: true };
            },
        },
    ],
});
