const { OptionType, definePlugin, definePluginSettings, stores } = equicord;

const AUTO_MODERATION_ACTION = 24;

const PRONOUN_MAP: Record<string, string> = {
    he: "he/him",
    she: "she/her",
    they: "they/them",
    it: "it/its",
    any: "any pronouns",
    other: "other pronouns",
    ask: "ask me my pronouns",
    avoid: "avoid pronouns, use my name",
};

const settings = definePluginSettings({
    pronounsFormat: {
        type: OptionType.SELECT,
        description: "The format for pronouns to appear in chat",
        options: [
            { label: "Lowercase", value: "LOWERCASE", default: true },
            { label: "Capitalized", value: "CAPITALIZED" },
        ],
    },
    showSelf: {
        type: OptionType.BOOLEAN,
        description: "Enable or disable showing pronouns for yourself",
        default: true,
    },
});

let selfId: string | null = null;
const cache = new Map<string, string>(); // userId -> raw pronouns ("" = none)
const inFlight = new Set<string>();

function formatPronouns(raw: string): string {
    const cleaned = raw.trim().replace(/\n+/g, "");
    if (!cleaned) return "";
    if (settings.store.pronounsFormat === "CAPITALIZED") {
        return cleaned.replace(/\b[a-z]/g, c => c.toUpperCase());
    }
    return cleaned.toLowerCase();
}

function prefetchPronouns(userId: string): void {
    if (cache.has(userId) || inFlight.has(userId)) return;
    inFlight.add(userId);
    fetch(`https://pronoundb.org/api/v2/lookup?platform=discord&ids=${encodeURIComponent(userId)}`)
        .then(res => (res.ok ? res.json() : null))
        .then(data => {
            const sets: string[] | undefined = data?.[userId]?.sets?.en;
            if (!Array.isArray(sets) || sets.length === 0) {
                cache.set(userId, "");
                return;
            }
            const mapped = sets.length === 1
                ? (PRONOUN_MAP[sets[0]] ?? sets[0])
                : sets.join("/");
            cache.set(userId, mapped);
        })
        .catch(() => {})
        .finally(() => inFlight.delete(userId));
}

definePlugin({
    name: "UserMessagesPronouns",
    description: "Adds pronouns to chat user messages",
    authors: [
        { name: "Tyman", id: "487443883127472129" },
        { name: "TheKodeToad", id: "706152404072267788" },
        { name: "V", id: "343383572805058560" },
        { name: "Elvyra", id: "708275751816003615" },
    ],
    tags: ["Chat", "Appearance"],
    settings,

    start() {
        const me = stores.me();
        if (typeof me?.id === "string") selfId = me.id;
    },

    stop() {
        selfId = null;
        cache.clear();
        inFlight.clear();
    },

    gateway: {
        READY(data: { user?: { id?: string; pronouns?: string }; user_profile?: { pronouns?: string } }) {
            if (typeof data?.user?.id === "string") {
                selfId = data.user.id;
                const ownPronouns = data.user_profile?.pronouns ?? data.user.pronouns;
                if (typeof ownPronouns === "string" && ownPronouns.trim()) {
                    cache.set(selfId, ownPronouns.trim());
                }
            }
        },
        USER_UPDATE(data: { id?: string; pronouns?: string }) {
            if (typeof data?.id === "string" && typeof data?.pronouns === "string" && data.pronouns.trim()) {
                cache.set(data.id, data.pronouns.trim());
            }
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            const uid = msg?.author?.id;
            if (typeof uid !== "string" || msg.author?.bot || msg.author?.system || msg.type === AUTO_MODERATION_ACTION) return;
            const currentSelfId = selfId ?? stores.me()?.id ?? null;
            if (!settings.store.showSelf && uid === currentSelfId) return;

            const directPronouns = typeof msg.member?.pronouns === "string" && msg.member.pronouns.trim()
                ? msg.member.pronouns
                : typeof msg.author?.pronouns === "string" && msg.author.pronouns.trim()
                    ? msg.author.pronouns
                    : undefined;
            if (directPronouns && !cache.has(uid)) {
                cache.set(uid, directPronouns);
            }

            if (!cache.has(uid)) {
                prefetchPronouns(uid);
                return;
            }
            const raw = cache.get(uid);
            if (!raw) return;
            const formatted = formatPronouns(raw);
            if (!formatted) return;
            const tag = `(${formatted})`;
            if (msg.member && typeof msg.member === "object") {
                const base = msg.member.nick || msg.author.global_name || msg.author.username || "";
                if (base && !base.includes(tag)) {
                    msg.member.nick = `${base} ${tag}`;
                    return msg;
                }
            } else if (typeof msg.author.global_name === "string" && !msg.author.global_name.includes(tag)) {
                msg.author.global_name = `${msg.author.global_name} ${tag}`;
                return msg;
            } else if (typeof msg.author.username === "string" && !msg.author.username.includes(tag)) {
                msg.author.global_name = `${msg.author.username} ${tag}`;
                return msg;
            }
        },
    },
});
