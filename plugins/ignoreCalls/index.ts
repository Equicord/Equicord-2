const { OptionType, definePlugin, definePluginSettings, native, stores, ui } = equicord;

const settings = definePluginSettings({
    permanentlyIgnoredUsers: {
        type: OptionType.STRING,
        description: "User or DM channel IDs (comma + space) who should be permanently ignored",
        default: "",
    },
});

type Call = { channel_id: string; ringing?: string[]; ongoing_rings?: string[]; };
const temporary = new Set<string>();
const removers: (() => void)[] = [];
let self: string | undefined;

function permanent(): Set<string> {
    return new Set(settings.store.permanentlyIgnoredUsers.split(",").map(id => id.trim()).filter(Boolean));
}

function isChannelIgnored(channelId: string): boolean {
    const perm = permanent();
    if (temporary.has(channelId) || perm.has(channelId)) return true;

    const ch = stores.channel(channelId);
    if (ch?.type === 1) {
        const recipientIds: string[] = [];
        if (Array.isArray(ch.recipient_ids)) {
            for (const id of ch.recipient_ids) recipientIds.push(String(id));
        }
        if (Array.isArray(ch.recipients)) {
            for (const u of ch.recipients) {
                if (u?.id) recipientIds.push(String(u.id));
            }
        }
        for (const uid of recipientIds) {
            if (temporary.has(uid) || perm.has(uid)) return true;
        }
    }
    return false;
}

function intercept(call: Call) {
    const selfId = self || (stores.me()?.id ? String(stores.me()?.id) : undefined);
    const id = call?.channel_id ? String(call.channel_id) : "";
    if (!selfId || !id || !call.ringing?.includes(selfId)) return;
    if (!isChannelIgnored(id)) return;
    return {
        ...call,
        ringing: call.ringing.filter(uid => uid !== selfId),
        ...(call.ongoing_rings ? { ongoing_rings: call.ongoing_rings.filter(uid => uid !== selfId) } : {}),
    };
}

function dmChannel(event: Equicord.UiClickEvent): string | undefined {
    if (event.channelId) {
        const channel = stores.channel(event.channelId);
        if (channel?.type === 1 || channel?.type === 3) return event.channelId;
    }
    if (event.userId) {
        const direct = stores.channels().find(channel =>
            channel.type === 1 && (
                channel.recipient_ids?.includes(event.userId)
                || channel.recipients?.some((user: { id: string; }) => user.id === event.userId)
            ),
        );
        if (direct?.id) return String(direct.id);
    }
    return undefined;
}

definePlugin({
    name: "IgnoreCalls",
    description: "Allows you to ignore calls from specific users or dm groups.",
    authors: [
        { name: "TheArmagan", id: "707309693449535599" },
        { name: "thororen", id: "848339671629299742" },
    ],
    tags: ["Voice"],
    settings,

    start() {
        const me = stores.me();
        if (me?.id) self = String(me.id);
        for (const navId of ["user-context", "gdm-context"] as const) {
            for (const item of [
                { duration: "temporary" as const, id: "vc-ignore-calls-temp", label: "Temporarily Ignore Calls" },
                { duration: "permanent" as const, id: "vc-ignore-calls-perm", label: "Permanently Ignore Calls" },
            ]) {
                removers.push(ui.contextMenus.add(navId, {
                    id: item.id,
                    label: item.label,
                    icon: "icons/HeadphonesSlash.svg",
                    onClick(event) {
                        const id = dmChannel(event);
                        if (!id) {
                            native.showToast?.("No DM or group DM channel found.", "warning");
                            return;
                        }
                        const list = item.duration === "permanent" ? permanent() : temporary;
                        const ignored = !list.delete(id);
                        if (ignored) list.add(id);
                        if (item.duration === "permanent") {
                            settings.store.permanentlyIgnoredUsers = [...list].join(", ");
                        }
                        native.showToast?.(
                            ignored
                                ? `${item.duration === "permanent" ? "Permanently" : "Temporarily"} ignoring calls for this channel.`
                                : "Stopped ignoring calls for this channel.",
                            "info",
                        );
                    },
                }));
            }
        }
    },

    stop() {
        for (const remove of removers.splice(0)) remove();
        temporary.clear();
        self = undefined;
    },

    gateway: {
        READY(data: { user?: { id?: string; }; }) {
            if (data?.user?.id) self = String(data.user.id);
        },
    },

    gatewayBefore: {
        CALL_CREATE: intercept,
        CALL_UPDATE: intercept,
    },
});
