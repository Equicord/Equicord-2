const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const settings = definePluginSettings({
    colorEffects: {
        type: OptionType.BOOLEAN,
        description: "Enable yellow/red colouring as you get closer to the character limit",
        default: true,
    },
});

const BUTTON_ID = "character-counter";
let removeBtn: (() => void) | undefined;

function getLimit(): number {
    const me = stores.me();
    return Number(me?.premium_type ?? me?.premiumType) === 2 ? 4000 : 2000;
}

function getSemanticColor(percentage: number): "default" | "muted" | "brand" | "danger" {
    if (!settings.store.colorEffects) return "default";
    if (percentage < 50) return "muted";
    if (percentage < 90) return "brand";
    return "danger";
}

function count(text: string): string {
    const limit = getLimit();
    const chars = text.length;
    const percentage = (chars / limit) * 100;
    const label = `${chars}/${limit}`;
    const color = getSemanticColor(percentage);
    const words = text.trim() ? text.trim().split(/\s+/).length : 0;
    const bytes = new TextEncoder().encode(text).length;

    ui.chatButtons.update(BUTTON_ID, {
        label,
        showLabel: true,
        tooltip: `${label} chars | ${words} word(s) | ${bytes} bytes (click to recount clipboard)`,
        color,
        active: settings.store.colorEffects && percentage >= 90,
        variant: settings.store.colorEffects && percentage >= 90 ? "danger" : "secondary",
    });
    return label;
}

definePlugin({
    name: "CharacterCounter",
    description: "Adds a character counter to the chat input",
    tags: ["Utility"],
    authors: [
        { name: "thororen", id: "848339671629299742" },
        { name: "creations", id: "209830981060788225" },
    ],
    settings,

    start() {
        removeBtn = ui.chatButtons.add(BUTTON_ID, {
            icon: "icons/Text.svg",
            tooltip: "Count Clipboard Text",
            onClick() {
                const text = native.readClipboard?.() ?? "";
                const label = count(text);
                if (!text.length) {
                    native.showToast?.(`Clipboard is empty (${label}).`, "info");
                }
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = undefined;
    },

    onBeforeMessageSend(_channelId, msg) {
        if (typeof msg?.content === "string") {
            count(msg.content);
        }
    },

    commands: [{
        name: "charcount",
        description: "Count characters, words, and UTF-8 bytes of text",
        usage: "/charcount <text>",
        execute(ctx) {
            const text = ctx.rawArgs;
            const chars = count(text);
            const words = text.trim() ? text.trim().split(/\s+/).length : 0;
            const bytes = new TextEncoder().encode(text).length;
            return { reply: `${chars} chars | ${words} word(s) | ${bytes} bytes` };
        },
    }],
});
