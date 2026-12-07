const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    clickMethod: {
        description: "Change the button to view the raw content/data of any message.",
        type: OptionType.SELECT,
        options: [
            { label: "Left Click to view the raw content.", value: "Left", default: true },
            { label: "Right click to view the raw content.", value: "Right" },
        ],
    },
    messageContextMenu: {
        description: "Show in message context menu",
        type: OptionType.BOOLEAN,
        default: false,
    },
    sortKeys: {
        description: "Alphabetically sort the keys of the raw data.",
        type: OptionType.BOOLEAN,
        default: true,
    },
    stripSensitiveData: {
        description: "Remove sensitive data from the raw data, such as your email and phone number.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

const SENSITIVE_KEYS = new Set(["email", "phone", "token", "mfa_enabled"]);

function sanitize(value: any): any {
    if (Array.isArray(value)) return value.map(sanitize);
    if (!value || typeof value !== "object") return value;
    const keys = Object.keys(value);
    if (settings.store.sortKeys) keys.sort();
    const out: Record<string, any> = {};
    for (const k of keys) {
        if (settings.store.stripSensitiveData && SENSITIVE_KEYS.has(k)) continue;
        out[k] = sanitize(value[k]);
    }
    return out;
}

const cleanups: (() => void)[] = [];

definePlugin({
    name: "ViewRaw",
    description: "Copy and view the raw content/data of any message, channel or guild",
    tags: ["Chat", "Developers"],
    authors: [
        { name: "King Fish", id: "499400512559382538" },
        { name: "V", id: "343383572805058560" },
        { name: "rad", id: "610945092504780823" },
        { name: "lillith <3", id: "799319081723232267" },
    ],
    settings,

    start() {
        const copyRaw = (kind: string) => (event?: { messageId?: string; channelId?: string; guildId?: string; userId?: string }) => {
            let data: any;
            if (kind === "user") {
                data = (event?.userId && stores.user(event.userId)) || stores.me();
            } else if (kind === "guild") {
                data = (event?.guildId && stores.guild(event.guildId)) || stores.guilds()[0];
            } else if (kind === "channel") {
                data = (event?.channelId && stores.channel(event.channelId)) || stores.channels()[0];
            } else {
                if (event?.channelId && event?.messageId) {
                    data = stores.message(event.channelId, event.messageId);
                }
                if (!data && event?.channelId) {
                    data = stores.messages(event.channelId, 1)[0];
                }
                if (!data) {
                    const chans = stores.channels();
                    for (const c of chans) {
                        const recent = stores.messages(c.id, 1)[0];
                        if (recent) { data = recent; break; }
                    }
                }
            }
            if (!data) {
                native.showToast?.(`ViewRaw: no cached ${kind} data yet`, 2);
                return;
            }
            const formatted = JSON.stringify(sanitize(data), null, 2);
            native.copyToClipboard?.(formatted);
            const preview = formatted.length > 600 ? `${formatted.slice(0, 600)}\n... (${formatted.length} bytes copied)` : formatted;
            ui.modals.alert(`View Raw — ${kind}`, preview);
            native.showToast?.(`ViewRaw: copied ${formatted.length}B ${kind} JSON`, 1);
        };
        cleanups.push(
            ui.messagePopover.add("view-raw", {
                label: "View Raw",
                clickMethod: settings.store.clickMethod,
                onClick: copyRaw("message"),
            }),
            ui.contextMenus.add("guild-context", { id: "vc-view-guild-raw", label: "View Raw", onClick: copyRaw("guild") }),
            ui.contextMenus.add("channel-context", { id: "vc-view-channel-raw", label: "View Raw", onClick: copyRaw("channel") }),
            ui.contextMenus.add("user-context", { id: "vc-view-user-raw", label: "View Raw", onClick: copyRaw("user") }),
        );
        if (settings.store.messageContextMenu) {
            cleanups.push(ui.contextMenus.add("message", { id: "vc-view-message-raw", label: "View Raw", onClick: copyRaw("message") }));
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "viewraw",
            description: "Copy raw JSON for a message, channel, guild, or user to clipboard",
            usage: "/viewraw <message|channel|guild|user> [id]",
            execute(ctx) {
                const kind = (ctx.args[0] || "channel").toLowerCase();
                const id = ctx.args[1] || "";
                let data: any;
                if (kind === "message" || kind === "msg") {
                    data = id ? stores.message(ctx.channelId, id) : stores.messages(ctx.channelId, 1)[0];
                } else if (kind === "channel") {
                    data = stores.channel(id || ctx.channelId);
                } else if (kind === "guild" || kind === "server") {
                    const gid = id || stores.channel(ctx.channelId)?.guild_id;
                    data = gid ? stores.guild(gid) : undefined;
                } else if (kind === "user") {
                    data = id ? stores.user(id) : stores.me();
                }
                if (!data) {
                    messages.sendBotMessage(ctx.channelId, `ViewRaw: could not find ${kind} ${id || "(current)"}.`);
                    return { cancel: true };
                }
                const formatted = JSON.stringify(sanitize(data), null, 2);
                native.copyToClipboard?.(formatted);
                messages.sendBotMessage(ctx.channelId, `ViewRaw: copied ${formatted.length} bytes of ${kind} JSON to clipboard.`);
                return { cancel: true };
            },
        },
    ],
});
