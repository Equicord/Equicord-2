const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const settings = definePluginSettings({
    showAvatars: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show avatars in the typing indicator",
    },
    showRoleColors: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the typing indicator",
    },
    alternativeFormatting: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show a more useful message when several users are typing",
    },
    amITyping: {
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
        description: "Shows you if other people can see you typing",
    },
});

const TYPING_TTL_MS = 10_000;
const activeTypers = new Map<string, Map<string, number>>();
let removeSlot: (() => void) | null = null;

function getCurrentTypers(channelId: string): string[] {
    const channelMap = activeTypers.get(channelId);
    if (!channelMap) return [];
    const now = Date.now();
    const names: string[] = [];
    for (const [uid, expiresAt] of channelMap.entries()) {
        if (expiresAt <= now) {
            channelMap.delete(uid);
            continue;
        }
        const user = stores.user(uid);
        names.push(user?.global_name || user?.username || uid);
    }
    if (channelMap.size === 0) activeTypers.delete(channelId);
    return names;
}

definePlugin({
    name: "TypingTweaks",
    description: "Show avatars and role colours in the typing indicator",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "zt", id: "289556910426816513" },
        { name: "sadan", id: "521819891141967883" },
        { name: "MrDiamond", id: "523338295644782592" },
    ],
    settings,

    start() {
        removeSlot = ui.chatButtons.add("typing-tweaks", {
            icon: "icons/Keyboard.svg",
            label: "Typing Tweaks",
            showAvatars: settings.store.showAvatars,
            showRoleColors: settings.store.showRoleColors,
            alternativeFormatting: settings.store.alternativeFormatting,
            onClick(event) {
                const typers = event.channelId ? getCurrentTypers(event.channelId) : [];
                const statusLines = [
                    typers.length
                        ? `Currently typing: ${typers.join(", ")}`
                        : "Currently typing: nobody in this channel",
                    "",
                    `Show Avatars: ${settings.store.showAvatars ? "On" : "Off"}`,
                    `Show Role Colors: ${settings.store.showRoleColors ? "On" : "Off"}`,
                    `Alternative Formatting: ${settings.store.alternativeFormatting ? "On" : "Off"}`,
                ];
                ui.modals.confirm({
                    title: "Typing Tweaks",
                    body: statusLines.join("\n"),
                    confirmText: settings.store.alternativeFormatting ? "Disable Alt Formatting" : "Enable Alt Formatting",
                    onConfirm() {
                        settings.store.alternativeFormatting = !settings.store.alternativeFormatting;
                        native.showToast?.(
                            `TypingTweaks: alternative formatting ${settings.store.alternativeFormatting ? "enabled" : "disabled"}.`,
                            "info",
                        );
                    },
                });
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
        activeTypers.clear();
    },

    gateway: {
        TYPING_START(data: Record<string, any>) {
            const channelId = data?.channel_id ? String(data.channel_id) : "";
            const userId = data?.user_id ? String(data.user_id) : "";
            if (!channelId || !userId) return;
            let channelMap = activeTypers.get(channelId);
            if (!channelMap) {
                channelMap = new Map<string, number>();
                activeTypers.set(channelId, channelMap);
            }
            channelMap.set(userId, Date.now() + TYPING_TTL_MS);
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            const channelId = data?.channel_id ? String(data.channel_id) : "";
            const userId = data?.author?.id ? String(data.author.id) : "";
            if (!channelId || !userId) return;
            activeTypers.get(channelId)?.delete(userId);
        },
    },
});
