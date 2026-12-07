import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    lightness: {
        description: "Lightness, in %. Change if the colors are too light or too dark",
        type: OptionType.NUMBER,
        default: 70,
    },
    saturation: {
        description: "Saturation, in %. Change if the colors are too vibrant or dull",
        type: OptionType.NUMBER,
        default: 100,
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

function hashHue(userId: string): number {
    const input = `${userId}:${settings.store.seed || ""}`;
    let h = 2166136261;
    for (let i = 0; i < input.length; i++) {
        h ^= input.charCodeAt(i);
        h = Math.imul(h, 16777619);
    }
    return Math.abs(h) % 360;
}

let removeDeco: (() => void) | null = null;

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
        removeDeco = ui.messageDecorations.add("irc-colors", {
            icon: "icons/PaintPalette.svg",
            label: "IRC Username Colors",
            lightness: settings.store.lightness,
            saturation: settings.store.saturation,
            async onClick(event) {
                const msg = await getContextMessage(event);
                const userId = msg?.author?.id || event.userId;
                if (!userId) {
                    native.showToast?.("Could not identify the selected message’s author.", "info");
                    return;
                }
                const hue = hashHue(userId);
                const css = `hsl(${hue}, ${settings.store.saturation}%, ${settings.store.lightness}%)`;
                const user = stores.user(userId);
                const name = user?.global_name || user?.username || userId;
                native.copyToClipboard?.(css);
                native.showToast?.(`IrcColors: copied ${name}'s color (${css})`, "success");
            },
        });
    },

    stop() {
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
                const hue = hashHue(id);
                const css = `hsl(${hue}, ${settings.store.saturation}%, ${settings.store.lightness}%)`;
                native.copyToClipboard?.(css);
                messages.sendBotMessage(ctx.channelId, `IRC color for ${id}: ${css}`);
                return { cancel: true };
            },
        },
    ],
});
