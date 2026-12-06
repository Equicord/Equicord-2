const { OptionType, definePlugin, definePluginSettings, storage } = equicord;

const PACKS_KEY = "stickerPacks";

const settings = definePluginSettings({
    promptToUpload: {
        type: OptionType.BOOLEAN,
        description: "Inserts the sticker into your chatbar instead of sending immediately",
        default: false,
    },
    packs: {
        type: OptionType.COMPONENT,
        description: "Packs",
        render(): Equicord.UiNode {
            const packs = storage.get<string[]>(PACKS_KEY, []);
            return {
                type: "stack",
                children: [
                    { type: "text", text: `Installed external sticker packs: ${Array.isArray(packs) ? packs.length : 0}`, size: 12, color: "muted" },
                    { type: "button", id: "ms-clear", label: "Clear Packs", action: "clear" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "clear") storage.set(PACKS_KEY, []);
        },
    },
});

definePlugin({
    name: "MoreStickers",
    description: "Adds sticker packs from other social media platforms. (e.g. LINE)",
    tags: ["Chat", "Emotes", "Media"],
    authors: [
        { name: "Leko", id: "108153734541942784" },
        { name: "ArjixWasTaken", id: "674710789138939916" },
    ],
    settings,
});
