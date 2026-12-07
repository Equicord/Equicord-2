const { OptionType, definePlugin, definePluginSettings, dataStore, ui, messages, userSettings, native } = equicord;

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

function resolveFolderKey(event: Equicord.UiClickEvent): string {
    if (event.guildId) {
        const folders = userSettings.get<any[]>("guild_folders", []);
        if (Array.isArray(folders)) {
            const match = folders.find(
                f => f?.id != null && Array.isArray(f.guild_ids) && f.guild_ids.map(String).includes(String(event.guildId)),
            );
            if (match?.id != null) return String(match.id);
        }
        return "";
    }
    return event.value && /^\d+$/.test(event.value) ? event.value : "";
}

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
            icon: "icons/Folder.svg",
            id: "vc-custom-folder-icon",
            label: "Change Folder Icon",
            onClick(event) {
                const folderKey = resolveFolderKey(event);
                if (!folderKey) {
                    native.showToast?.("Select a server in a folder or use /foldericon <folderId> <url>.", "info");
                    return;
                }
                const clip = (native.readClipboard?.() ?? "").trim();
                const isUrl = /^https?:\/\/\S+$/i.test(clip);

                if (folderKey && isUrl) {
                    const existing = folderIconMap[folderKey];
                    ui.modals.confirm({
                        title: "Change Folder Icon",
                        body: `Set custom icon for folder/server ${folderKey}?\n\nNew URL: ${clip}${existing ? `\nCurrent URL: ${existing}` : ""}`,
                        confirmText: "Save Icon",
                        onConfirm() {
                            folderIconMap[folderKey] = clip;
                            void dataStore.set(STORE_KEY, folderIconMap);
                            native.showToast?.(`Saved custom folder icon for ${folderKey}.`, "success");
                        },
                    });
                    return;
                }

                if (folderKey && folderIconMap[folderKey]) {
                    const current = folderIconMap[folderKey];
                    ui.modals.confirm({
                        title: "Custom Folder Icon",
                        body: `Current icon for ${folderKey}:\n${current}\n\nCopy a new https:// image URL to clipboard to replace it, or confirm to clear.`,
                        confirmText: "Clear Icon",
                        onConfirm() {
                            delete folderIconMap[folderKey];
                            void dataStore.set(STORE_KEY, folderIconMap);
                            native.showToast?.(`Cleared custom folder icon for ${folderKey}.`, "info");
                        },
                    });
                    return;
                }

                const savedEntries = Object.entries(folderIconMap);
                const list = savedEntries.length
                    ? `\n\nSaved icons (${savedEntries.length}):\n${savedEntries.slice(0, 10).map(([k, v]) => `• ${k}: ${v}`).join("\n")}`
                    : "";
                ui.modals.alert(
                    "Custom Folder Icons",
                    `Copy an https:// PNG/image URL to your clipboard and click "Change Folder Icon" again, or use /foldericon <folderId> <url|clear>.${list}`,
                );
            },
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
                if (!/^\d+$/.test(folderId) || !url) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /foldericon <folderId> <url|clear>");
                    return { cancel: true };
                }
                if (url.toLowerCase() === "clear") {
                    delete folderIconMap[folderId];
                    void dataStore.set(STORE_KEY, folderIconMap);
                    messages.sendBotMessage(ctx.channelId, `Cleared custom folder icon for ${folderId}.`);
                } else {
                    if (!/^https?:\/\/\S+$/i.test(url)) return { reply: "Enter an HTTP or HTTPS image URL." };
                    folderIconMap[folderId] = url;
                    void dataStore.set(STORE_KEY, folderIconMap);
                    messages.sendBotMessage(ctx.channelId, `Set custom folder icon for ${folderId}: ${url}`);
                }
                return { cancel: true };
            },
        },
    ],
});
