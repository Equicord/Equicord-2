const { OptionType, definePlugin, definePluginSettings, ui, messages, RestAPI, native } = equicord;

const settings = definePluginSettings({
    migrationVersion: { type: OptionType.NUMBER, description: "The current migration version of the settings.", default: 1, hidden: true },
    acknowledgedNotices: { type: OptionType.CUSTOM, description: "One-time notices that the user has acknowledged.", default: {}, hidden: true },
    settingsSearch: {
        type: OptionType.COMPONENT,
        description: "Search Questify settings.",
        render(): Equicord.UiNode {
            return { type: "text", text: "Questify manages Discord Quests visibility and status.", color: "muted" };
        },
    },
    questFeatures: {
        type: OptionType.COMPONENT,
        description: "Select which Quest features to disable.",
        render(): Equicord.UiNode {
            return { type: "switch", id: "q-all", label: "Disable all Quest features", value: Boolean(settings.store.disableQuestsEverything), action: "toggle-all" };
        },
        onAction(action: string) {
            if (action === "toggle-all") settings.store.disableQuestsEverything = !settings.store.disableQuestsEverything;
        },
    },
    disableQuestsEverything: { type: OptionType.BOOLEAN, description: "Disable all Quest features.", default: false, restartNeeded: true, hidden: true },
    disableSponsoredBanner: { type: OptionType.BOOLEAN, description: "Disable the sponsored banner on the Quest page.", default: false, hidden: true },
    disableAccountPanelPromo: { type: OptionType.BOOLEAN, description: "Disable the promoted Quest popup above your account panel.", default: false, hidden: true },
    disableAccountPanelQuestProgress: { type: OptionType.BOOLEAN, description: "Disable active and completed Quest progress above your account panel.", default: false, restartNeeded: true, hidden: true },
    disableOrbsAndQuestsBadges: { type: OptionType.BOOLEAN, description: "Disable the Quest badge on user profiles.", default: false, restartNeeded: true, hidden: true },
    disableFriendsListPromo: { type: OptionType.BOOLEAN, description: "Disable the promotion of Quests for games played by friends.", default: false, restartNeeded: true, hidden: true },
    disableMembersListPromo: { type: OptionType.BOOLEAN, description: "Disable the actively playing icon in members list items.", default: false, restartNeeded: true, hidden: true },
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
        render(): Equicord.UiNode { return { type: "divider" }; },
    },
    preventNotificationCombinations: { type: OptionType.CUSTOM, description: "Reward and task combinations ignored by Quest Button visibility, badge count, and new Quest alerts.", default: [], hidden: true },
    preventNotificationTerms: { type: OptionType.STRING, description: "Comma-separated terms ignored by Quest Button visibility, badge count, and new Quest alerts.", default: "", hidden: true },
    hiddenQuestCombinations: { type: OptionType.CUSTOM, description: "Reward and task combinations hidden from the Quests page and ignored by all Questify settings.", default: [], hidden: true },
    hiddenQuestTerms: { type: OptionType.STRING, description: "Comma-separated terms hidden from the Quests page and ignored by all Questify settings.", default: "", hidden: true },
    questButton: {
        type: OptionType.COMPONENT,
        description: "Customize the Quest button in the server list.",
        render(): Equicord.UiNode { return { type: "divider" }; },
    },
    questButtonDisplay: { type: OptionType.CUSTOM, description: "Which display type to use for the Quest button in the server list.", default: "always", restartNeeded: true, hidden: true },
    questButtonIndicator: { type: OptionType.CUSTOM, description: "Which display type to use for the unclaimed indicator on the Quest button in the server list.", default: "badge", hidden: true },
    questButtonBadgeCount: { type: OptionType.NUMBER, description: "The current number of relevant unclaimed Quests.", default: 0, hidden: true },
    questButtonBadgeColor: { type: OptionType.NUMBER, description: "The color of the Quest button badge in the server list.", default: 0, hidden: true },
    questButtonLeftClickAction: { type: OptionType.CUSTOM, description: "The action to perform when left-clicking the Quest button in the server list.", default: "open-quests", hidden: true },
    questButtonMiddleClickAction: { type: OptionType.CUSTOM, description: "The action to perform when middle-clicking the Quest button in the server list.", default: "plugin-settings", hidden: true },
    questButtonRightClickAction: { type: OptionType.CUSTOM, description: "The action to perform when right-clicking the Quest button in the server list.", default: "context-menu", hidden: true },
    questNotifications: {
        type: OptionType.COMPONENT,
        description: "Configure Quest completed and new Quest detected notifications.",
        render(): Equicord.UiNode { return { type: "divider" }; },
    },
    notifyOnQuestComplete: { type: OptionType.BOOLEAN, description: "Show a notification when a Quest is completed.", default: true, hidden: true },
    notifyOnNewQuests: { type: OptionType.BOOLEAN, description: "Show a notification when new Quests are detected.", default: true, hidden: true },
    notifyOnNewExcludedQuests: { type: OptionType.BOOLEAN, description: "Show a notification when new excluded Quests are detected.", default: false, hidden: true },
    questCompletedAlertSound: { type: OptionType.STRING, description: "The sound to play when a Quest is completed.", default: "", hidden: true },
    questCompletedAlertVolume: { type: OptionType.NUMBER, description: "The volume for the Quest completed alert sound.", default: 50, hidden: true },
    questFetchInterval: { type: OptionType.NUMBER, description: "The interval in seconds to fetch Quests from Discord.", default: 1800, hidden: true },
    newQuestAlertSound: { type: OptionType.STRING, description: "The sound to play when new Quests are detected.", default: "", hidden: true },
    newQuestAlertVolume: { type: OptionType.NUMBER, description: "The volume for the new Quest alert sound.", default: 50, hidden: true },
    newExcludedQuestAlertSound: { type: OptionType.STRING, description: "The sound to play when new excluded Quests are detected.", default: "", hidden: true },
    newExcludedQuestAlertVolume: { type: OptionType.NUMBER, description: "The volume for the new excluded Quest alert sound.", default: 50, hidden: true },
    questTiles: {
        type: OptionType.COMPONENT,
        description: "Customize the appearance of Quest tiles in the Quests page.",
        render(): Equicord.UiNode { return { type: "divider" }; },
    },
    questTileUnclaimedColor: { type: OptionType.CUSTOM, description: "The color of unclaimed Quest tiles in the Quests page.", default: {}, hidden: true },
    questTileClaimedColor: { type: OptionType.CUSTOM, description: "The color of claimed Quest tiles in the Quests page.", default: {}, hidden: true },
    questTileIgnoredColor: { type: OptionType.CUSTOM, description: "The color of ignored Quest tiles in the Quests page.", default: {}, hidden: true },
    questTileExpiredColor: { type: OptionType.CUSTOM, description: "The color of expired Quest tiles in the Quests page.", default: {}, hidden: true },
    questTileGradient: { type: OptionType.STRING, description: "Style of the gradient used in the Quest tiles.", default: "default", hidden: true },
    questTilePreload: { type: OptionType.BOOLEAN, description: "Attempt to preload the assets for the Quest tiles.", default: true, hidden: true },
    reorderQuests: {
        type: OptionType.COMPONENT,
        description: "Sort Quests by their status.",
        render(): Equicord.UiNode { return { type: "divider" }; },
    },
    questOrder: { type: OptionType.CUSTOM, description: "Sort order for Quest status groups.", default: [], hidden: true },
    hiddenQuestStatuses: { type: OptionType.CUSTOM, description: "Quest status groups to hide.", default: [], hidden: true },
    unclaimedSubsort: { type: OptionType.STRING, description: "Subsort method for unclaimed Quests.", default: "ExpiringSoon", hidden: true },
    claimedSubsort: { type: OptionType.STRING, description: "Subsort method for claimed Quests.", default: "Recent", hidden: true },
    ignoredSubsort: { type: OptionType.STRING, description: "Subsort method for ignored Quests.", default: "ExpiringSoon", hidden: true },
    expiredSubsort: { type: OptionType.STRING, description: "Subsort method for expired Quests.", default: "Recent", hidden: true },
    isOnQuestsPage: { type: OptionType.BOOLEAN, description: "Whether the user is currently on the Quests page.", default: false, hidden: true },
    rememberQuestPageSort: { type: OptionType.BOOLEAN, description: "Remember the last used sort on the Quests page.", default: true, hidden: true },
    rememberQuestPageFilters: { type: OptionType.BOOLEAN, description: "Remember the last used filters on the Quests page.", default: true, hidden: true },
    lastQuestPageSort: { type: OptionType.STRING, description: "Remember the last used sort on the Quests page.", default: "", hidden: true },
    lastQuestPageFilters: { type: OptionType.CUSTOM, description: "Remember the last used filters on the Quests page.", default: {}, hidden: true },
    ignoredQuestIDs: { type: OptionType.CUSTOM, description: "An array of Quest IDs that are ignored.", default: [], hidden: true },
    resumeQuestIDs: { type: OptionType.CUSTOM, description: "An array of Quest IDs that are being or are queued to be auto-completed in the background.", default: [], hidden: true },
});

let removeBtn: (() => void) | null = null;

function formatQuestsList(rawQuests: any[]): { count: number; lines: string[]; } {
    const ignored = new Set<string>(
        Array.isArray(settings.store.ignoredQuestIDs) ? settings.store.ignoredQuestIDs.map(String) : [],
    );
    const list = rawQuests.filter(q => !ignored.has(String(q?.id ?? "")));
    const unclaimed = list.filter(quest => {
        const status = quest?.user_status;
        const expiry = Date.parse(quest?.config?.expires_at || "");
        return !status?.claimed_at && (status?.completed_at || !Number.isFinite(expiry) || expiry > Date.now());
    }).length;
    settings.store.questButtonBadgeCount = unclaimed;
    ui.serverList.update("questify-button", {
        label: unclaimed ? `Quests · ${unclaimed}` : "Quests",
        tooltip: `${unclaimed} unclaimed quests`,
        showLabel: unclaimed > 0,
    });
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

definePlugin({
    name: "Questify",
    description: "Enhance specific Quest features, disable annoyances, or completely remove Quests.",
    tags: ["Appearance", "Customisation", "Privacy", "Utility"],
    authors: [{ name: "Etorix", id: "94597845868355584" }],
    settings,

    start() {
        if (!settings.store.disableQuestsEverything && String(settings.store.questButtonDisplay) !== "never") {
            removeBtn = ui.serverList.add("questify-button", {
                icon: "icons/Quests.svg",
                label: "Quests",
                onClick() {
                    void RestAPI.get<any>("/quests/@me")
                        .then(res => {
                            const raw: any[] = Array.isArray(res.body?.quests) ? res.body.quests : [];
                            const { count, lines } = formatQuestsList(raw);
                            if (!lines.length) {
                                native.showToast?.("Questify: no active Quests available.", "info");
                                return;
                            }
                            ui.modals.alert(`Active Discord Quests (${count})`, lines.join("\n"));
                        })
                        .catch(() => {
                            native.showToast?.("Questify: failed to fetch quests.", "danger");
                        });
                },
            });
        }
    },

    gateway: {
        QUESTS_USER_STATUS_UPDATE() {
            if (!removeBtn) return;
            void RestAPI.get<{ quests?: any[] }>("/quests/@me")
                .then(({ body }) => {
                    if (removeBtn && Array.isArray(body?.quests)) formatQuestsList(body.quests);
                })
                .catch(() => {});
        },
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },

    commands: [
        {
            name: "quests",
            description: "Fetch your current Discord Quests via REST API",
            execute(ctx) {
                void RestAPI.get<any>("/quests/@me")
                    .then(res => {
                        const raw: any[] = Array.isArray(res.body?.quests) ? res.body.quests : [];
                        const { count, lines } = formatQuestsList(raw);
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
