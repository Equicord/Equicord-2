const { OptionType, definePlugin, definePluginSettings, dataStore, ui, messages } = equicord;

const STORE_KEY = "CustomFolderIcons_icons";
let folderIconMap: Record<string, string> = {};

const settings = definePluginSettings({
    solidIcon: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Use a solid background on the background of the image",
    },
    folderIcons: {
        type: OptionType.COMPONENT,
        hidden: true,
        description: "folder icon settings",
        render(): Equicord.UiNode {
            return {
                type: "text",
                text: `${Object.keys(folderIconMap).length} custom folder icon(s) saved.`,
                color: "muted",
            };
        },
    },
});

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "CustomFolderIcons",
    description: "Customize folder icons with any png",
    tags: ["Appearance", "Customisation", "Organisation"],
    authors: [{ name: "sadan", id: "521819891141967883" }],
    settings,

    async start() {
        const saved = await dataStore.get<Record<string, string>>(STORE_KEY);
        if (saved && typeof saved === "object") folderIconMap = { ...saved };
        removeMenu = ui.contextMenus.add("guild-context", {
            id: "vc-custom-folder-icon",
            label: "Change Folder Icon",
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "foldericon",
            description: "Set or clear a custom icon URL for a server folder ID",
            usage: "/foldericon <folderId> <url|clear>",
            execute(ctx) {
                const folderId = (ctx.args[0] || "").trim();
                const url = (ctx.args[1] || "").trim();
                if (!folderId || !url) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /foldericon <folderId> <url|clear>");
                    return { cancel: true };
                }
                if (url.toLowerCase() === "clear") {
                    delete folderIconMap[folderId];
                    void dataStore.set(STORE_KEY, folderIconMap);
                    messages.sendBotMessage(ctx.channelId, `Cleared custom folder icon for ${folderId}.`);
                } else {
                    folderIconMap[folderId] = url;
                    void dataStore.set(STORE_KEY, folderIconMap);
                    messages.sendBotMessage(ctx.channelId, `Set custom folder icon for ${folderId}: ${url}`);
                }
                return { cancel: true };
            },
        },
    ],
});
