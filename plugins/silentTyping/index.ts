const { OptionType, definePlugin, definePluginSettings, native, stores, ui } = equicord;

const clickActions = [
    { label: "Toggle Typing Globally", value: "global" },
    { label: "Toggle Typing in Channel", value: "channel", default: true },
    { label: "Toggle Typing in Guild", value: "guild" },
] as const;

const settings = definePluginSettings({
    isEnabled: {
        type: OptionType.BOOLEAN,
        description: "Hide that you are typing.",
        default: true,
        onChange: refresh,
    },
    enabledGlobally: {
        type: OptionType.BOOLEAN,
        description: "Enable Silent Typing globally.",
        default: true,
        onChange: refresh,
    },
    showIcon: {
        type: OptionType.BOOLEAN,
        description: "Show the typing toggle in the chat bar.",
        default: true,
        onChange: syncSlots,
    },
    contextMenu: {
        type: OptionType.BOOLEAN,
        description: "Show the typing toggle in channel context menus.",
        default: true,
        onChange: syncSlots,
    },
    hideParameters: {
        type: OptionType.SELECT,
        description: "Hide incoming typing indicators based on the conversation type.",
        options: [
            { label: "Show all", value: "none", default: true },
            { label: "Hide in servers", value: "servers" },
            { label: "Hide in direct messages", value: "direct" },
            { label: "Hide all", value: "all" },
        ],
    },
    defaultHidden: {
        type: OptionType.BOOLEAN,
        description: "Hide typing in locations with no exception.",
        default: true,
        onChange: refresh,
    },
    alwaysEnableInActiveVoiceChat: {
        type: OptionType.BOOLEAN,
        description: "Show typing in the voice channel you are connected to.",
        default: false,
        onChange: refresh,
    },
    temporaryEnableThresholdServers: {
        type: OptionType.NUMBER,
        description: "Seconds to show typing after sending a message in a server.",
        default: 0,
        onChange: refresh,
    },
    temporaryEnableThresholdDirectMessages: {
        type: OptionType.NUMBER,
        description: "Seconds to show typing after sending a message in a direct message.",
        default: 0,
        onChange: refresh,
    },
    enabledLocations: {
        type: OptionType.STRING,
        description: "Comma-separated channel and server IDs to hide when Default Hidden is off.",
        default: "",
        onChange: refresh,
    },
    disabledLocations: {
        type: OptionType.STRING,
        description: "Comma-separated channel and server IDs to show when Default Hidden is on.",
        default: "",
        onChange: refresh,
    },
    chatIconLeftClickAction: {
        type: OptionType.SELECT,
        description: "What clicking the typing icon toggles.",
        options: clickActions,
    },
});

let lastChannelId: string | undefined;
let removeButton: (() => void) | undefined;
let removeMenus: (() => void)[] = [];
let refreshTimer: number | undefined;

function exceptionIds(): string[] {
    const { defaultHidden, enabledLocations, disabledLocations } = settings.store;
    return (defaultHidden ? disabledLocations : enabledLocations).split(",").map(id => id.trim()).filter(Boolean);
}

function enabled() {
    return settings.store.isEnabled && settings.store.enabledGlobally;
}

function typingHidden(channelId?: string) {
    if (!enabled()) return false;

    const channel = channelId ? stores.channel(channelId) : undefined;
    const exceptions = exceptionIds();
    const configuredException = Boolean(channelId && exceptions.includes(channelId))
        || Boolean(channel?.guild_id && exceptions.includes(channel.guild_id));
    if (settings.store.defaultHidden === configuredException) return false;
    if (!channelId) return true;

    const me = stores.me()?.id;
    if (settings.store.alwaysEnableInActiveVoiceChat && me && stores.voiceState(me)?.channel_id === channelId) return false;

    const threshold = channel?.guild_id
        ? settings.store.temporaryEnableThresholdServers
        : settings.store.temporaryEnableThresholdDirectMessages;
    if (threshold > 0 && me) {
        const recent = stores.messages(channelId, 50).some(message => message.author?.id === me
            && Date.now() < Date.parse(message.timestamp) + threshold * 1000);
        if (recent) return false;
    }
    return true;
}

function buttonState() {
    const active = typingHidden(lastChannelId);
    return { icon: "icons/Keyboard.svg", active, color: active ? "danger" : "default", tooltip: active ? "Typing Hidden" : "Typing Visible" };
}

function refresh() {
    const { defaultHidden, alwaysEnableInActiveVoiceChat, temporaryEnableThresholdServers, temporaryEnableThresholdDirectMessages } = settings.store;
    native.setSilentTyping?.(enabled() && defaultHidden && !exceptionIds().length
        && !alwaysEnableInActiveVoiceChat && !temporaryEnableThresholdServers && !temporaryEnableThresholdDirectMessages);
    if (removeButton) ui.chatButtons.update("silent-typing", buttonState());
}

function toggleLocation(id: string) {
    const ids = new Set(exceptionIds());
    if (!ids.delete(id)) ids.add(id);
    const key = settings.store.defaultHidden ? "disabledLocations" : "enabledLocations";
    settings.store[key] = [...ids].join(", ");
    refresh();
}

function toggleCurrent(channelId?: string, guildId?: string) {
    lastChannelId = channelId ?? lastChannelId;
    const action = settings.store.chatIconLeftClickAction;
    if (action === "guild") {
        const id = guildId ?? (channelId && stores.channel(channelId)?.guild_id);
        if (id) toggleLocation(id);
    } else if (action === "channel" && channelId) {
        toggleLocation(channelId);
    } else {
        settings.store.enabledGlobally = !settings.store.enabledGlobally;
        refresh();
    }
}

function syncSlots() {
    if (settings.store.showIcon && !removeButton) {
        removeButton = ui.chatButtons.add("silent-typing", {
            ...buttonState(),
            onClick: ({ channelId, guildId }) => toggleCurrent(channelId, guildId),
        });
    } else if (!settings.store.showIcon && removeButton) {
        removeButton();
        removeButton = undefined;
    }

    if (settings.store.contextMenu && !removeMenus.length) {
        for (const target of ["channel-context", "guild-context", "textarea-context"]) {
            removeMenus.push(ui.contextMenus.add(target, {
                id: "silent-typing",
                icon: "icons/Keyboard.svg",
                label: "Toggle Silent Typing",
                onClick({ channelId, guildId }) {
                    lastChannelId = channelId ?? lastChannelId;
                    const id = target === "guild-context" ? guildId : channelId;
                    if (id) toggleLocation(id);
                    else toggleCurrent();
                },
            }));
        }
    } else if (!settings.store.contextMenu) {
        removeMenus.forEach(remove => remove());
        removeMenus = [];
    }
}

definePlugin({
    name: "SilentTyping",
    description: "Hide that you are typing.",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    tags: ["Chat", "Privacy"],
    settings,
    start() {
        syncSlots();
        refresh();
    },
    stop() {
        clearTimeout(refreshTimer);
        removeButton?.();
        removeButton = undefined;
        removeMenus.forEach(remove => remove());
        removeMenus = [];
        lastChannelId = undefined;
        native.setSilentTyping?.(false);
    },
    onBeforeRestRequest(request) {
        if (request.method !== "POST") return;
        const channelId = /^\/channels\/(\d+)\/typing(?:\?|$)/.exec(request.url)?.[1];
        if (!channelId) return;
        lastChannelId = channelId;
        const hidden = typingHidden(channelId);
        if (removeButton) ui.chatButtons.update("silent-typing", buttonState());
        if (hidden) return { cancel: true };
    },
    gatewayBefore: {
        TYPING_START(data) {
            const scope = settings.store.hideParameters;
            if (scope === "all" || (scope === "servers" && data.guild_id) || (scope === "direct" && !data.guild_id)) return false;
        },
    },
    gateway: {
        MESSAGE_CREATE(message) {
            if (lastChannelId !== message.channel_id || message.author?.id !== stores.me()?.id) return;
            refresh();
            clearTimeout(refreshTimer);
            const threshold = message.guild_id
                ? settings.store.temporaryEnableThresholdServers
                : settings.store.temporaryEnableThresholdDirectMessages;
            if (threshold > 0) refreshTimer = setTimeout(refresh, threshold * 1000);
        },
    },
});
