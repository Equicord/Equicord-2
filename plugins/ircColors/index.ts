import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

let removeDeco: (() => void) | null = null;
let running = false;

function clampPercent(value: number, fallback: number): number {
    const n = Number(value);
    if (!Number.isFinite(n)) return fallback;
    return Math.max(0, Math.min(100, n));
}

function refreshDecorationMeta() {
    if (!running || !removeDeco) return;
    ui.messageDecorations.update("irc-colors", {
        lightness: clampPercent(settings.store.lightness, 70),
        saturation: clampPercent(settings.store.saturation, 100),
    });
}

const settings = definePluginSettings({
    lightness: {
        description: "Lightness, in %. Change if the colors are too light or too dark",
        type: OptionType.NUMBER,
        default: 70,
        onChange: refreshDecorationMeta,
    },
    saturation: {
        description: "Saturation, in %. Change if the colors are too vibrant or dull",
        type: OptionType.NUMBER,
        default: 100,
        onChange: refreshDecorationMeta,
    },
    seed: {
        description: "Changing this will shuffle everyone's username color to a new color",
        type: OptionType.STRING,
        default: "",
    },
    memberListColors: {
        description: "Replace role colors in the member list",
        restartNeeded: true,
        type: OptionType.BOOLEAN,
        default: true,
    },
    applyColorOnlyToUsersWithoutColor: {
        description: "Apply colors only to users who don't have a predefined color",
        restartNeeded: false,
        type: OptionType.BOOLEAN,
        default: false,
    },
    applyColorOnlyInDms: {
        description: "Apply colors only in direct messages; do not apply colors in servers.",
        restartNeeded: false,
        type: OptionType.BOOLEAN,
        default: false,
    },
});

function hashHue(userId: string, includeSeed = true): number {
    const input = includeSeed ? `${userId}${settings.store.seed || ""}` : userId;
    let h = 2166136261;
    for (let i = 0; i < input.length; i++) {
        h ^= input.charCodeAt(i);
        h = Math.imul(h, 16777619);
    }
    return ((h >>> 0) % 360);
}

function calculateColorForUser(userId: string, channelId?: string): string | null {
    const channel = channelId ? stores.channel(channelId) : undefined;
    const isPrivate = channel ? (channel.type === 1 || channel.type === 3 || !channel.guild_id) : false;

    if (settings.store.applyColorOnlyInDms && channel && !isPrivate) {
        return null;
    }

    const lightness = clampPercent(settings.store.lightness, 70);
    const saturation = clampPercent(settings.store.saturation, 100);
    let hue = hashHue(userId, true);

    // Guarantee minimum hue contrast against self in DMs (matches upstream IrcColors)
    if (isPrivate) {
        const currentUserId = stores.me()?.id;
        if (currentUserId && userId !== currentUserId) {
            const currentHue = hashHue(currentUserId, false);
            const otherHue = hashHue(userId, false);
            const diff = Math.min(Math.abs(currentHue - otherHue), 360 - Math.abs(currentHue - otherHue));
            if (diff < 70) {
                hue = (otherHue + 180) % 360;
                return `hsl(${hue}, 100%, ${lightness}%)`;
            }
        }
    }

    return `hsl(${hue}, ${saturation}%, ${lightness}%)`;
}

definePlugin({
    name: "IrcColors",
    description: "Makes username colors in chat unique, like in IRC clients",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "Grzesiek11", id: "368475654662127616" },
        { name: "jamesbt365", id: "158567567487795200" },
    ],
    settings,

    start() {
        running = true;
        removeDeco = ui.messageDecorations.add("irc-colors", {
            icon: "icons/PaintPalette.svg",
            label: "IRC Username Colors",
            tooltip: "Copy author's deterministic IRC username color",
            lightness: clampPercent(settings.store.lightness, 70),
            saturation: clampPercent(settings.store.saturation, 100),
            async onClick(event) {
                const msg = await getContextMessage(event);
                const userId = msg?.author?.id || event.userId;
                if (!userId) {
                    native.showToast?.("Could not identify the selected message’s author.", "info");
                    return;
                }
                const css = calculateColorForUser(String(userId), event.channelId ?? msg?.channel_id);
                if (!css) {
                    native.showToast?.("IrcColors: Apply Color Only In DMs is enabled (skipped server channel).", "info");
                    return;
                }
                const user = stores.user(String(userId));
                const name = user?.global_name || user?.username || userId;
                native.copyToClipboard?.(css);
                native.showToast?.(`IrcColors: copied ${name}'s color (${css})`, "success");
            },
        });
    },

    stop() {
        running = false;
        removeDeco?.();
        removeDeco = null;
    },

    commands: [
        {
            name: "irccolor",
            description: "Compute the deterministic IRC HSL color for a user ID",
            usage: "/irccolor [userId]",
            execute(ctx) {
                const id = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "0";
                const css = calculateColorForUser(id, ctx.channelId)
                    ?? `hsl(${hashHue(id, true)}, ${clampPercent(settings.store.saturation, 100)}%, ${clampPercent(settings.store.lightness, 70)}%)`;
                native.copyToClipboard?.(css);
                messages.sendBotMessage(ctx.channelId, `IRC color for ${id}: ${css}`);
                return { cancel: true };
            },
        },
    ],
});
