const { OptionType, definePlugin, definePluginSettings, ui, messages } = equicord;

const settings = definePluginSettings({
    colorEffects: {
        type: OptionType.BOOLEAN,
        description: "Enable yellow/red colouring as you get closer to the character limit",
        default: true,
    },
});

let removeBtn: (() => void) | null = null;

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
        removeBtn = ui.chatButtons.add("character-counter", {
            label: "Char Count",
            colorEffects: settings.store.colorEffects,
            onClick() {
                ui.modals.alert(
                    "Character Counter",
                    "Use /charcount <text> in chat to inspect exact character count (out of 2000), word count, and UTF-8 byte length.",
                );
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },

    commands: [
        {
            name: "charcount",
            description: "Count characters, words, and UTF-8 bytes of a message",
            usage: "/charcount <text>",
            execute(ctx) {
                const text = ctx.rawArgs;
                const chars = Array.from(text).length;
                const words = text.trim() ? text.trim().split(/\s+/).length : 0;
                const bytes = new TextEncoder().encode(text).length;
                messages.sendBotMessage(ctx.channelId, `${chars}/2000 chars | ${words} word(s) | ${bytes} bytes`);
                return { cancel: true };
            },
        },
    ],
});
