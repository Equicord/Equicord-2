const { OptionType, definePlugin, definePluginSettings, stores, notifications, localSocket } = equicord;

const settings = definePluginSettings({
    webSocketPort: {
        type: OptionType.NUMBER,
        description: "Websocket port",
        default: 42070,
    },
    preferUDP: {
        type: OptionType.BOOLEAN,
        description: "Enable if you use an older build of XSOverlay unable to connect through websockets. This setting is ignored on web.",
        default: false,
    },
    botNotifications: {
        type: OptionType.BOOLEAN,
        description: "Allow bot notifications",
        default: false,
    },
    serverNotifications: {
        type: OptionType.BOOLEAN,
        description: "Allow server notifications",
        default: true,
    },
    dmNotifications: {
        type: OptionType.BOOLEAN,
        description: "Allow Direct Message notifications",
        default: true,
    },
    groupDmNotifications: {
        type: OptionType.BOOLEAN,
        description: "Allow Group DM notifications",
        default: true,
    },
    callNotifications: {
        type: OptionType.BOOLEAN,
        description: "Allow call notifications",
        default: true,
    },
    pingColor: {
        type: OptionType.STRING,
        description: "User mention color",
        default: "#7289da",
    },
    channelPingColor: {
        type: OptionType.STRING,
        description: "Channel mention color",
        default: "#8a2be2",
    },
    soundPath: {
        type: OptionType.STRING,
        description: "Notification sound (default/warning/error)",
        default: "default",
    },
    timeout: {
        type: OptionType.NUMBER,
        description: "Notification duration (secs)",
        default: 3,
    },
    lengthBasedTimeout: {
        type: OptionType.BOOLEAN,
        description: "Extend duration with message length",
        default: true,
    },
    opacity: {
        type: OptionType.SLIDER,
        description: "Notif opacity",
        default: 1,
        markers: [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1],
    },
    volume: {
        type: OptionType.SLIDER,
        description: "Volume",
        default: 0.2,
        markers: [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1],
    },
});

let wsHandle: ReturnType<typeof localSocket.connectWs> | null = null;
let wsOpen = false;

function forwardToXSOverlay(title: string, content: string) {
    const baseTimeout = Number(settings.store.timeout) || 3;
    const timeout = settings.store.lengthBasedTimeout
        ? Math.min(10, baseTimeout + Math.floor(content.length / 40))
        : baseTimeout;
    const notif = {
        type: 1,
        timeout,
        height: 110,
        opacity: Number(settings.store.opacity) || 1,
        volume: Number(settings.store.volume) || 0.2,
        audioPath: settings.store.soundPath || "default",
        title,
        content,
        useBase64Icon: false,
        icon: "default",
        sourceApp: "Equicord",
    };
    const port = Math.max(1, Math.min(65535, Number(settings.store.webSocketPort) || 42070));
    try {
        if (settings.store.preferUDP) {
            localSocket.sendUdp(port, notif);
        } else if (wsHandle && wsOpen) {
            wsHandle.send({
                sender: "Equicord",
                target: "xsoverlay",
                command: "SendNotification",
                jsonData: JSON.stringify(notif),
                rawData: null,
            });
        }
    } catch {
        // XSOverlay not running locally; ignore silently
    }
}

definePlugin({
    name: "XSOverlay",
    description: "Forwards discord notifications to XSOverlay, for easy viewing in VR",
    tags: ["Notifications"],
    authors: [{ name: "nyako", id: "118437263754395652" }],
    settings,

    start() {
        if (!settings.store.preferUDP) {
            const port = Math.max(1, Math.min(65535, Number(settings.store.webSocketPort) || 42070));
            try {
                wsHandle = localSocket.connectWs(`ws://127.0.0.1:${port}/?client=Equicord`, {
                    onOpen() {
                        wsOpen = true;
                    },
                    onClose() {
                        wsOpen = false;
                        wsHandle = null;
                    },
                    onError() {
                        wsOpen = false;
                    },
                });
            } catch {
                wsHandle = null;
            }
        }
    },

    stop() {
        wsOpen = false;
        wsHandle?.close();
        wsHandle = null;
    },

    gateway: {
        CALL_UPDATE(data: Record<string, any>) {
            const me = stores.me()?.id;
            if (!settings.store.callNotifications || !me) return;
            const ringing: string[] = Array.isArray(data?.ringing) ? data.ringing.map(String) : [];
            if (!ringing.includes(me)) return;
            const ch = stores.channel(String(data.channel_id ?? ""));
            const title = "XSOverlay: Incoming call";
            const body = `${ch?.name || "Call"} is calling you...`;
            forwardToXSOverlay(title, body);
            notifications.show({ title, body, color: settings.store.pingColor });
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data?.content) return;
            if (data?.author?.bot && !settings.store.botNotifications) return;
            const me = stores.me()?.id;
            if (me && String(data?.author?.id ?? "") === me) return;
            const cid = String(data?.channel_id ?? "");
            const ch = stores.channel(cid);
            const isGuild = Boolean(data?.guild_id || ch?.guild_id);
            if (isGuild && !settings.store.serverNotifications) return;
            if (!isGuild && ch?.type === 3 && !settings.store.groupDmNotifications) return;
            if (!isGuild && ch?.type !== 3 && !settings.store.dmNotifications) return;
            const author = String(data?.author?.username ?? "User");
            const title = isGuild ? `${author} (#${ch?.name || cid})` : author;
            const body = String(data.content).slice(0, 200);
            forwardToXSOverlay(title, body);
            notifications.show({ title, body, color: settings.store.pingColor });
        },
    },
});
