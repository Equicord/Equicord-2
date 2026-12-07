const { OptionType, definePlugin, definePluginSettings, RestAPI, native, ui } = equicord;

const settings = definePluginSettings({
    compact: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Show a small text button instead of a server list icon",
    },
});

// Track latest message ID per channel so /readall can ack every unread channel in one bulk request.
const lastMessageByChannel = new Map<string, string>();
const readMessageByChannel = new Map<string, string>();

function collectUnread(): { channel_id: string; message_id: string; read_state_type: number }[] {
    const out: { channel_id: string; message_id: string; read_state_type: number }[] = [];
    for (const [channelId, lastId] of lastMessageByChannel) {
        if (readMessageByChannel.get(channelId) !== lastId) {
            out.push({ channel_id: channelId, message_id: lastId, read_state_type: 0 });
        }
    }
    return out;
}

function readAll(): void {
    const unread = collectUnread();
    if (unread.length === 0) {
        native.showToast?.("All channels are already read.");
        return;
    }
    RestAPI.post({
        url: "/read-states/ack-bulk",
        body: { read_states: unread },
    })
        .then(() => {
            for (const item of unread) {
                readMessageByChannel.set(item.channel_id, item.message_id);
            }
            native.showToast?.(`Marked ${unread.length} channel(s) as read.`);
        })
        .catch(() => native.showToast?.("Failed to mark channels as read."));
}

let removeBtn: (() => void) | null = null;

definePlugin({
    name: "ReadAllNotificationsButton",
    description: "Read all server notifications with a single button click!",
    authors: [
        { name: "kemo", id: "715746190813298788" },
        { name: "krystalskullofficial", id: "929208515883569182" },
    ],
    tags: ["Notifications", "Shortcuts"],
    settings,

    start() {
        removeBtn = ui.serverList.add("read-all", {
            label: "Read All",
            tooltip: "Mark all unread channels as read",
            onClick: readAll,
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
        lastMessageByChannel.clear();
        readMessageByChannel.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            lastMessageByChannel.clear();
            readMessageByChannel.clear();
            const entries = Array.isArray(data?.read_state?.entries) ? data.read_state.entries : [];
            for (const e of entries) {
                if (typeof e?.id === "string" && typeof e?.last_message_id === "string") {
                    readMessageByChannel.set(e.id, e.last_message_id);
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (!Array.isArray(g?.channels)) continue;
                    for (const ch of g.channels) {
                        if (typeof ch?.id === "string" && typeof ch?.last_message_id === "string") {
                            lastMessageByChannel.set(ch.id, ch.last_message_id);
                        }
                    }
                }
            }
        },
        MESSAGE_CREATE(msg: { channel_id?: string; id?: string }) {
            if (typeof msg?.channel_id === "string" && typeof msg?.id === "string") {
                lastMessageByChannel.set(msg.channel_id, msg.id);
            }
        },
        MESSAGE_ACK(data: { channel_id?: string; message_id?: string }) {
            if (typeof data?.channel_id === "string" && typeof data?.message_id === "string") {
                readMessageByChannel.set(data.channel_id, data.message_id);
            }
        },
    },

    onBeforeMessageSend(_channelId, message) {
        if (/^\/readall$/i.test(message.content?.trim() ?? "")) {
            readAll();
            return { cancel: true };
        }
    },
});
