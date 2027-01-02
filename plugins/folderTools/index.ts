import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { createFolder, moveGuildToFolder, reorderFolder, setFolderColor } from "@api/ServerList";
import { Devs } from "@utils/constants";
import { log } from "@utils/Logger";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

const spanish: Partial<Record<string, string>> = {
    "Add to New Folder": "Añadir a una carpeta nueva",
    "Remove from Folder": "Quitar de la carpeta",
    "Move Folder to Top": "Mover la carpeta al principio",
    "Reset Folder Color": "Restablecer el color de la carpeta",
    "Folder created.": "Carpeta creada.",
    "Server removed from the folder.": "Servidor quitado de la carpeta.",
    "Folder moved to the top.": "Carpeta movida al principio.",
    "Folder color reset.": "Color de la carpeta restablecido.",
    "Server folder settings changed before Discord applied the update": "La configuración de carpetas cambió antes de que Discord aplicara la actualización",
    "The guildFolders settings changed before the update": "La configuración de carpetas cambió antes de la actualización",
    "Server folders contain fields this client cannot safely edit": "Las carpetas de servidores contienen campos que este cliente no puede editar de forma segura",
    "Server folder settings are being loaded": "Se está cargando la configuración de carpetas",
    "Server folders could not be refreshed": "No se pudieron volver a cargar las carpetas de servidores",
    "Server folder settings were refreshed. Review them and try again.": "Se volvió a cargar la configuración de carpetas. Revísala e inténtalo de nuevo.",
    "Discord's server folder update could not be confirmed": "No se pudo confirmar que Discord actualizara las carpetas de servidores",
    "The server folder update is no longer current": "La actualización de carpetas de servidores ya no está vigente",
};

function label(source: string) {
    const locale = equicord.userSettings.getSetting<string>("localization", "locale");
    return locale?.split("-")[0] === "es" && Object.hasOwn(spanish, source) ? spanish[source] ?? source : source;
}

async function run(available: () => boolean, task: () => Promise<unknown>, done: string) {
    try {
        if (!available()) return;
        await task();
        showToast?.(label(done), "success");
    } catch (error) {
        showToast?.(label(error instanceof Error ? error.message : String(error)), "critical");
    }
}

function writableRows() {
    const rows = equicord.userSettings.getGuildFolders();
    return rows?.length && equicord.userSettings.getProto() !== null ? rows : null;
}

function loadFolderSettings() {
    return equicord.userSettings.folders.load().catch(error => log.warn("Could not load server folder settings.", error));
}

const guildMenu: NavContextMenuPatchCallback = (children, { guildId }) => {
    if (!guildId) return;
    const findGuild = () => writableRows()?.find(row => row.guildIds.includes(guildId));
    const guild = findGuild();
    if (!guild) return;
    const folderId = guild.folderId;
    const available = () => {
        const current = findGuild();
        return current !== undefined && current.folderId === folderId;
    };
    const group: Equicord.ContextMenuRow[] = [];
    if (folderId === undefined) {
        group.push({
            id: "vc-folderTools-newFolder",
            label: label("Add to New Folder"),
            onClick: () => void run(available, () => createFolder([guildId]), "Folder created."),
        });
    } else {
        group.push({
            id: "vc-folderTools-leaveFolder",
            label: label("Remove from Folder"),
            onClick: () => void run(available, () => moveGuildToFolder(guildId, null), "Server removed from the folder."),
        });
    }
    children.push(group);
};

const folderMenu: NavContextMenuPatchCallback = (children, { folderId }) => {
    if (!folderId) return;
    const findFolder = () => writableRows()?.find(entry => entry.folderId === folderId);
    const row = findFolder();
    if (!row) return;
    const group: Equicord.ContextMenuRow[] = [{
        id: "vc-folderTools-moveToTop",
        label: label("Move Folder to Top"),
        onClick: () => void run(() => findFolder() !== undefined, () => reorderFolder(folderId, 0), "Folder moved to the top."),
    }];
    if (row.color !== undefined) {
        group.push({
            id: "vc-folderTools-clearColor",
            label: label("Reset Folder Color"),
            onClick: () => void run(() => findFolder()?.color !== undefined, () => setFolderColor(folderId, null), "Folder color reset."),
        });
    }
    children.push(group);
};

definePlugin({
    name: "FolderTools",
    description: "Create, order and recolor server folders from their context menus",
    tags: ["Servers", "Utility"],
    authors: [Devs.thororen],

    start: loadFolderSettings,
    gateway: { READY: loadFolderSettings },
    contextMenus: {
        "guild-context": guildMenu,
        "folder-context": folderMenu,
    },
});
