const { OptionType, definePlugin, definePluginSettings, RestAPI } = equicord;

const sedRegex =
    /^s(?<sep>[/|$#@!])(?<match>(?!\1)(?:(?![^\\]\1).)*.|)\1(?<replace>(?!\1)(?:(?![^\\]\1).)*.|)\1?(?<modes>[rgmisudyv]*)$/;

const settings = definePluginSettings({
    regexByDefault: {
        description: "Inverts the `r` flag, so using the `r` flag enables non-regex mode, and omitting it uses regex mode.",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

interface LastOwnMessage {
    id: string;
    content: string;
    hasAttachments: boolean;
}

let selfId: string | null = null;
const lastOwnByChannel = new Map<string, LastOwnMessage>();

definePlugin({
    name: "SedEnhanced",
    description: "Expands on Discord's rudimentary `sed` support.",
    authors: [
        { name: "dawn", id: "604653220341743618" },
        { name: "Willow", id: "965933914092888074" },
        { name: "kat", id: "665120188047556609" },
    ],
    tags: ["Chat"],
    settings,

    start() {
        lastOwnByChannel.clear();
    },

    stop() {
        lastOwnByChannel.clear();
        selfId = null;
    },

    gateway: {
        READY(data: { user?: { id?: string } }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (!selfId || msg?.author?.id !== selfId) return;
            if (typeof msg.channel_id !== "string" || typeof msg.id !== "string") return;
            lastOwnByChannel.set(msg.channel_id, {
                id: msg.id,
                content: typeof msg.content === "string" ? msg.content : "",
                hasAttachments: Array.isArray(msg.attachments) && msg.attachments.length > 0,
            });
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (typeof msg?.channel_id !== "string" || typeof msg?.id !== "string") return;
            const prev = lastOwnByChannel.get(msg.channel_id);
            if (!prev || prev.id !== msg.id) return;
            if (typeof msg.content === "string") prev.content = msg.content;
            if (Array.isArray(msg.attachments)) prev.hasAttachments = msg.attachments.length > 0;
        },
        MESSAGE_DELETE(data: { channel_id?: string; id?: string }) {
            if (typeof data?.channel_id !== "string" || typeof data?.id !== "string") return;
            if (lastOwnByChannel.get(data.channel_id)?.id === data.id) {
                lastOwnByChannel.delete(data.channel_id);
            }
        },
    },

    onBeforeMessageSend(channelId, message) {
        if (!message.content) return;
        const matchObj = message.content.match(sedRegex);
        const groups = matchObj?.groups;
        if (!groups || groups.match == null || groups.replace == null || groups.modes == null) return;

        const toEdit = lastOwnByChannel.get(channelId);
        if (!toEdit) return { cancel: true };

        let pattern = groups.match;
        let replace = groups.replace;
        const flags = groups.modes.split("");
        const isRegex = flags.includes("r") !== settings.store.regexByDefault;

        if (!isRegex) {
            const escapeChars = /\\([*?+/])/g;
            pattern = pattern.replace(escapeChars, (_m, x: string) => x);
            replace = replace.replace(escapeChars, (_m, x: string) => x);
        }

        let find: string | RegExp = pattern;
        if (isRegex) {
            try {
                const regexFlags = flags.filter(f => "gmisudyv".includes(f)).join("");
                find = new RegExp(pattern, regexFlags);
            } catch {
                return { cancel: true };
            }
        }

        const replaced = flags.includes("g")
            ? typeof find === "string"
                ? toEdit.content.split(find).join(replace)
                : toEdit.content.replace(find.global ? find : new RegExp(find.source, `${find.flags}g`), replace)
            : toEdit.content.replace(find, replace);

        if (!replaced.trim() && !toEdit.hasAttachments) {
            lastOwnByChannel.delete(channelId);
            RestAPI.del({ url: `/channels/${channelId}/messages/${toEdit.id}` }).catch(() => {});
        } else if (replaced !== toEdit.content) {
            toEdit.content = replaced;
            RestAPI.patch({ url: `/channels/${channelId}/messages/${toEdit.id}`, body: { content: replaced } }).catch(() => {});
        }

        return { cancel: true };
    },
});
