const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    resendOnFail: {
        description: "This will attempt to resend a forwarded message if the forward fails. Could cause unintentional pings or text spam. Bypasses NSFW restrictions.",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    forwardPreface: {
        description: "What should the forwarded message be prefaced with",
        type: OptionType.SELECT,
        options: [
            { label: ">", value: ">", default: true },
            { label: "-#", value: "-#" },
        ],
    },
    dontFollowForwards: {
        description: "After forwarding a single message, don't jump to it. Hold shift to ignore this behavior.",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
    selfForward: {
        description: "Show the current channel in the forward list popup.",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
});

const cachedMessages = new Map<string, { content: string; attachments: string[] }>();

definePlugin({
    name: "BetterForwards",
    description: "Message forward utilities including NSFW bypass and UI improvements.",
    authors: [
        { name: "thororen", id: "848339671629299742" },
        { name: "sadan", id: "521819891141967883" },
        { name: "nin0dev", id: "1395533040914141235" },
        { name: "VillainsRule", id: "0" },
        { name: "Davri", id: "457579346282938368" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    stop() {
        cachedMessages.clear();
    },

    gateway: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.id !== "string") return;
            if (cachedMessages.size >= 1000) {
                const oldest = cachedMessages.keys().next().value;
                if (oldest !== undefined) cachedMessages.delete(oldest);
            }
            const attachments = Array.isArray(msg.attachments)
                ? msg.attachments.map((a: any) => a?.url).filter((u: unknown): u is string => typeof u === "string")
                : [];
            cachedMessages.set(msg.id, {
                content: typeof msg.content === "string" ? msg.content : "",
                attachments,
            });
        },
    },

    onBeforeRestRequest(req) {
        if (!settings.store.resendOnFail) return;
        if (req.method !== "POST" || !req.body || typeof req.body !== "object") return;
        if (!/^\/channels\/\d+\/messages$/.test(req.url)) return;
        // Discord message forwards set message_reference.type === 1 (FORWARD).
        const ref = req.body.message_reference;
        if (!ref || ref.type !== 1 || typeof ref.message_id !== "string") return;
        const orig = cachedMessages.get(ref.message_id);
        if (!orig) return;
        const preface = settings.store.forwardPreface === "-#" ? "-# " : "> ";
        const lines: string[] = [];
        if (orig.content) {
            lines.push(
                orig.content
                    .split("\n")
                    .map(line => `${preface}${line}`)
                    .join("\n"),
            );
        }
        if (orig.attachments.length > 0) lines.push(orig.attachments.join("\n"));
        if (lines.length === 0) return;

        // Convert to a plain quoted resend so NSFW/cross-channel forward restrictions never block it.
        delete req.body.message_reference;
        req.body.content = lines.join("\n");
    },
});
