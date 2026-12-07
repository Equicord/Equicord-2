const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const settings = definePluginSettings({
    colorEffects: {
        type: OptionType.BOOLEAN,
        description: "Enable colouring as you get closer to the character limit",
        default: true,
    },
});

const BUTTON_ID = "character-counter";
let removeBtn: (() => void) | undefined;

function count(text: string) {
    const me = stores.me();
    const limit = Number(me?.premium_type ?? me?.premiumType) === 2 ? 4000 : 2000;
    const chars = text.length;
    const fraction = chars / limit;
    const label = `${chars}/${limit}`;
    ui.chatButtons.update(BUTTON_ID, {
        label,
        showLabel: true,
        color: settings.store.colorEffects && fraction >= 0.9 ? "danger" : "default",
        variant: settings.store.colorEffects && fraction >= 0.9 ? "danger" : "secondary",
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
                const text = native.readClipboard?.();
                if (typeof text === "string") count(text);
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = undefined;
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
