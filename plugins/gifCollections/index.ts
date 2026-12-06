const { OptionType, definePlugin, definePluginSettings, dataStore, messages, native } = equicord;

const DATA_COLLECTION_NAME = "gif-collections-collections";

interface GifCollection {
    name: string;
    gifs: string[];
}

let collections: GifCollection[] = [];

const settings = definePluginSettings({
    itemPrefix: {
        description: "The prefix for gif items.",
        type: OptionType.STRING,
        default: "gc-item:",
        restartNeeded: true,
    },
    collectionPrefix: {
        description: "The prefix for collections.",
        type: OptionType.STRING,
        default: "gc:",
        restartNeeded: true,
    },
    onlyShowCollections: {
        description: "Only show collections in the GIF picker.",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
    stopWarnings: {
        description: "Skip deletion confirmation dialogs.",
        type: OptionType.BOOLEAN,
        default: false,
    },
    showCopyImageLink: {
        description: "Show copy image link option in context menus.",
        type: OptionType.BOOLEAN,
        default: false,
    },
    preventDuplicates: {
        description: "Prevent adding the same GIF to a collection multiple times.",
        type: OptionType.BOOLEAN,
        default: false,
    },
    defaultEmptyCollectionImage: {
        description: "The image shown when a collection has no images.",
        type: OptionType.STRING,
        default: "https://c.tenor.com/YEG33HsLEaIAAAAC/parksandrec-oops.gif",
    },
    collectionsSortType: {
        description: "The type of sorting for collections.",
        type: OptionType.NUMBER,
        default: 0,
        hidden: true,
    },
    collectionsSortOrder: {
        description: "The order of sorting for collections.",
        type: OptionType.STRING,
        default: "asc",
        hidden: true,
    },
    collectionsSort: {
        type: OptionType.COMPONENT,
        description: "Decide how to sort collections.",
        render(): Equicord.UiNode {
            return {
                type: "text",
                text: `${collections.length} GIF collection(s) saved. Sort order: ${settings.store.collectionsSortOrder}.`,
                color: "muted",
            };
        },
    },
    importGifs: {
        type: OptionType.COMPONENT,
        description: "Import collections.",
        render(): Equicord.UiNode {
            return { type: "button", id: "import-gifs", label: "Import Collections", variant: "secondary", action: "import" };
        },
        onAction(action: string) {
            if (action === "import") {
                void equicord.files.pickJson().then(raw => {
                    if (!raw) return;
                    try {
                        const parsed = JSON.parse(raw);
                        if (Array.isArray(parsed)) {
                            collections = parsed;
                            void dataStore.set(DATA_COLLECTION_NAME, collections);
                            native.showToast?.(`Imported ${collections.length} GIF collection(s)`);
                        }
                    } catch { /* ignore invalid json */ }
                });
            }
        },
    },
    exportGifs: {
        type: OptionType.COMPONENT,
        description: "Export collections.",
        render(): Equicord.UiNode {
            return { type: "button", id: "export-gifs", label: "Export Collections", variant: "secondary", action: "export" };
        },
        onAction(action: string) {
            if (action === "export") {
                void equicord.files.saveJson("gif-collections.json", JSON.stringify(collections, null, 2));
            }
        },
    },
    resetCollections: {
        type: OptionType.COMPONENT,
        description: "Reset collections.",
        render(): Equicord.UiNode {
            return { type: "button", id: "reset-gifs", label: "Reset Collections", variant: "danger", action: "reset" };
        },
        onAction(action: string) {
            if (action === "reset") {
                collections = [];
                void dataStore.set(DATA_COLLECTION_NAME, []);
                native.showToast?.("GifCollections: reset all collections");
            }
        },
    },
});

definePlugin({
    name: "GifCollections",
    description: "Allows you to create collections of gifs.",
    tags: ["Chat", "Emotes"],
    authors: [{ name: "creations", id: "209830981060788225" }],
    settings,

    async start() {
        const saved = await dataStore.get<GifCollection[]>(DATA_COLLECTION_NAME);
        if (Array.isArray(saved)) collections = saved;
    },

    commands: [
        {
            name: "gifcol",
            description: "Manage GIF collections (add, list, remove)",
            usage: "/gifcol <add|list|remove> [name] [url]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const name = (ctx.args[1] || "").trim();
                const url = (ctx.args[2] || "").trim();
                if (sub === "add" && name && url) {
                    let col = collections.find(c => c.name.toLowerCase() === name.toLowerCase());
                    if (!col) {
                        col = { name, gifs: [] };
                        collections.push(col);
                    }
                    if (!settings.store.preventDuplicates || !col.gifs.includes(url)) {
                        col.gifs.push(url);
                    }
                    void dataStore.set(DATA_COLLECTION_NAME, collections);
                    messages.sendBotMessage(ctx.channelId, `Added GIF to collection "${col.name}" (${col.gifs.length} total).`);
                } else if (sub === "remove" && name) {
                    collections = collections.filter(c => c.name.toLowerCase() !== name.toLowerCase());
                    void dataStore.set(DATA_COLLECTION_NAME, collections);
                    messages.sendBotMessage(ctx.channelId, `Removed GIF collection "${name}".`);
                } else {
                    const lines = collections.map(c => `• ${c.name} (${c.gifs.length} GIFs)`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? lines.join("\n") : "No GIF collections yet.");
                }
                return { cancel: true };
            },
        },
    ],
});
