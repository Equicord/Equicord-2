const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const MOYAI = "🗿";
const MOYAI_URL = "https://github.com/Equicord/Equibored/raw/main/sounds/moyai/moyai.mp3";
const MOYAI_URL_HD = "https://github.com/Equicord/Equibored/raw/main/sounds/moyai/moyai.wav";

const blockedUsers = new Set<string>();
const customMoyaiIds = new Set<string>();

function isMoyaiEmoji(emoji: { name?: string; id?: string } | null | undefined): boolean {
    if (!emoji) return false;
    if (emoji.name === MOYAI) return true;
    if (typeof emoji.name === "string" && /mo[ay]ai/i.test(emoji.name)) return true;
    if (typeof emoji.id === "string" && customMoyaiIds.has(emoji.id)) return true;
    return false;
}

function boom(): void {
    const url = settings.store.quality === "HD" ? MOYAI_URL_HD : MOYAI_URL;
    native.playAudio?.(url, Number(settings.store.volume) || 0.5);
}

function countOccurrences(haystack: string, needle: string): number {
    let count = 0;
    let idx = 0;
    while ((idx = haystack.indexOf(needle, idx)) !== -1) {
        count++;
        idx += needle.length;
    }
    return count;
}

const settings = definePluginSettings({
    volume: {
        description: "Volume of the 🗿🗿🗿",
        type: OptionType.SLIDER,
        markers: [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1],
        default: 0.5,
    },
    quality: {
        description: "Quality of the 🗿🗿🗿",
        type: OptionType.SELECT,
        options: [
            { label: "Normal", value: "Normal", default: true },
            { label: "HD", value: "HD" },
        ],
    },
    triggerWhenUnfocused: {
        description: "Trigger the 🗿 even when the window is unfocused",
        type: OptionType.BOOLEAN,
        default: true,
    },
    ignoreBots: {
        description: "Ignore bots",
        type: OptionType.BOOLEAN,
        default: true,
    },
    ignoreBlocked: {
        description: "Ignore blocked users",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

definePlugin({
    name: "Moyai",
    description: "Plays a 🗿 sound effect whenever a moyai emoji is sent, reacted, or used as a voice effect in your current channel.",
    authors: [
        { name: "Megumin", id: "545581357812678656" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],
    tags: ["Fun"],
    settings,

    stop() {
        blockedUsers.clear();
        customMoyaiIds.clear();
    },

    gateway: {
        READY(data: { relationships?: { id?: string; type?: number }[]; guilds?: { emojis?: { id?: string; name?: string }[] }[] }) {
            blockedUsers.clear();
            customMoyaiIds.clear();
            if (Array.isArray(data?.relationships)) {
                for (const r of data.relationships) {
                    if (r?.type === 2 && typeof r.id === "string") blockedUsers.add(r.id);
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (!Array.isArray(g?.emojis)) continue;
                    for (const e of g.emojis) {
                        if (typeof e?.id === "string" && typeof e?.name === "string" && /mo[ay]ai/i.test(e.name)) {
                            customMoyaiIds.add(e.id);
                        }
                    }
                }
            }
        },
        RELATIONSHIP_ADD(r: { id?: string; type?: number }) {
            if (typeof r?.id === "string") {
                if (r.type === 2) blockedUsers.add(r.id);
                else blockedUsers.delete(r.id);
            }
        },
        RELATIONSHIP_REMOVE(r: { id?: string }) {
            if (typeof r?.id === "string") blockedUsers.delete(r.id);
        },
        MESSAGE_CREATE(msg: { author?: { id?: string; bot?: boolean }; content?: string }) {
            if (settings.store.ignoreBots && msg?.author?.bot) return;
            if (settings.store.ignoreBlocked && msg?.author?.id && blockedUsers.has(msg.author.id)) return;
            const content = typeof msg?.content === "string" ? msg.content : "";
            if (!content) return;
            let hits = countOccurrences(content, MOYAI);
            const customMatches = content.match(/<a?:[^:>]*mo[ay]ai[^:>]*:\d+>/gi);
            if (customMatches) hits += customMatches.length;
            const clamped = Math.min(hits, 5);
            for (let i = 0; i < clamped; i++) {
                if (i === 0) boom();
                else setTimeout(boom, i * 300);
            }
        },
        MESSAGE_REACTION_ADD(data: { user_id?: string; emoji?: { name?: string; id?: string } }) {
            if (settings.store.ignoreBlocked && data?.user_id && blockedUsers.has(data.user_id)) return;
            if (isMoyaiEmoji(data?.emoji)) boom();
        },
        VOICE_CHANNEL_EFFECT_SEND(data: { user_id?: string; emoji?: { name?: string; id?: string } }) {
            if (settings.store.ignoreBlocked && data?.user_id && blockedUsers.has(data.user_id)) return;
            if (isMoyaiEmoji(data?.emoji)) boom();
        },
    },
});
