const { OptionType, definePlugin, definePluginSettings, native, stores, ui } = equicord;

const settings = definePluginSettings({
    permanentlyIgnoredUsers: {
        type: OptionType.STRING,
        description: "DM or group DM channel IDs to ignore calls from, comma separated",
        default: "",
    },
});

type Call = { channel_id: string; ringing?: string[]; ongoing_rings?: string[]; };
const temporary = new Set<string>();
const removers: (() => void)[] = [];
let self: string | undefined;

function permanent() {
    return new Set(settings.store.permanentlyIgnoredUsers.split(",").map(id => id.trim()).filter(Boolean));
}

function intercept(call: Call) {
    const id = call.channel_id;
    if (!self || !call.ringing?.includes(self)) return;
    if (!temporary.has(id) && !permanent().has(id)) return;
    return {
        ...call,
        ringing: call.ringing.filter(id => id !== self),
        ...(call.ongoing_rings ? { ongoing_rings: call.ongoing_rings.filter(id => id !== self) } : {}),
    };
}

function dmChannel(event: Equicord.UiClickEvent) {
    if (event.target === "user-context" && event.userId) {
        const direct = stores.channels().find(channel => channel.type === 1 &&
            (channel.recipient_ids?.includes(event.userId) || channel.recipients?.some((user: { id: string }) => user.id === event.userId)));
        return direct?.id as string | undefined;
    }
    if (!event.channelId) return;
    const channel = stores.channel(event.channelId);
    if (channel?.type === 1 || channel?.type === 3) return event.channelId;
}

definePlugin({
    name: "IgnoreCalls",
    description: "Allows you to ignore calls from specific users or DM groups.",
    authors: [
        { name: "TheArmagan", id: "707309693449535599" },
        { name: "thororen", id: "848339671629299742" },
    ],
    tags: ["Voice"],
    settings,
    start() {
        self = stores.me()?.id;
        for (const navId of ["user-context", "gdm-context"]) {
            for (const duration of ["temporary", "permanent"] as const) {
                const label = { temporary: "Toggle Temporary Call Ignore", permanent: "Toggle Permanent Call Ignore" }[duration];
                removers.push(ui.contextMenus.add(navId, {
                    id: `ignore-calls-${duration}`,
                    label,
                    icon: "icons/BellSlash.svg",
                    onClick(event) {
                        const id = dmChannel(event);
                        if (!id) {
                            native.showToast?.("No DM or group DM channel found.", "warning");
                            return;
                        }
                        const list = duration === "permanent" ? permanent() : temporary;
                        const ignored = !list.delete(id);
                        if (ignored) list.add(id);
                        if (duration === "permanent") settings.store.permanentlyIgnoredUsers = [...list].join(", ");
                        native.showToast?.(ignored ? "Call ignore enabled for this channel." : "Call ignore disabled for this channel.");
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
        READY(data: { user: { id: string; }; }) {
            self = data.user.id;
        },
    },
    gatewayBefore: {
        CALL_CREATE: intercept,
        CALL_UPDATE: intercept,
    },
});
