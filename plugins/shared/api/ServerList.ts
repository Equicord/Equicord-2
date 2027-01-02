export const addServerListElement = equicord.ui.serverList.add.bind(equicord.ui.serverList);
export const updateServerListElement = equicord.ui.serverList.update.bind(equicord.ui.serverList);
export const removeServerListElement = equicord.ui.serverList.remove.bind(equicord.ui.serverList);
export const listServerListElements = equicord.ui.serverList.list.bind(equicord.ui.serverList);
export const openServerListElementMenu = equicord.ui.serverList.openMenu.bind(equicord.ui.serverList);

export type GuildFolder = Equicord.GuildFolder;

/** Display expanded folders in one shared, independently scrolling native column on Windows x64.
 * The main rail keeps its compact folder icons. Dispose to release this owner's request. */
export function addFolderSidebar(id: string): () => void {
    return addServerListElement(id, { position: "folderSidebar" });
}

/** Ordered native rail entries, including ungrouped servers. Undefined until the rail renders. */
export function getGuildFolders(): GuildFolder[] | undefined {
    return equicord.native.getGuildFolders?.() ?? undefined;
}

/** Observe first render, order, membership and metadata changes. Returns an unsubscribe function. */
export function onGuildFoldersChanged(listener: (folders: GuildFolder[] | undefined) => void): () => void {
    return equicord.gateway.on("equicord:guild-folders-changed", () => listener(getGuildFolders()));
}

/** Undefined until Phoenix has loaded this account's folder preferences. */
export function getExpandedFolders(): Set<string> | undefined {
    const ids = equicord.native.getExpandedFolders?.();
    return ids ? new Set(ids) : undefined;
}

/** Read the current rail's expansion after a native reload. Returns an unsubscribe function. */
export function onExpandedFoldersChanged(listener: (ids: Set<string> | undefined) => void): () => void {
    return equicord.gateway.on("equicord:guild-folders-expanded", () => listener(getExpandedFolders()));
}

export function isFolderExpanded(folderId: string): boolean | undefined {
    return getExpandedFolders()?.has(folderId);
}

/** The native rail resolves the current state when the queued action runs. */
export function toggleFolder(folderId: string): boolean {
    return equicord.native.toggleFolder?.(folderId) === true;
}

/** Queue a native rail update for a signed decimal guild folder ID. */
export function setFolderExpanded(folderId: string, expanded: boolean): boolean {
    return equicord.native.setFolderExpanded?.(folderId, expanded) === true;
}

/** Returns true when Phoenix accepts the collapse action for the current rail. */
export function collapseAllFolders(): boolean {
    return equicord.native.collapseAllFolders?.() === true;
}

/** Typed server rail writes. Servers must already be in the rail. See `equicord.userSettings.folders`. */
export const createFolder = equicord.userSettings.folders.create.bind(equicord.userSettings.folders);
export const renameFolder = equicord.userSettings.folders.rename.bind(equicord.userSettings.folders);
export const setFolderColor = equicord.userSettings.folders.setColor.bind(equicord.userSettings.folders);
export const reorderFolder = equicord.userSettings.folders.reorder.bind(equicord.userSettings.folders);
export const moveGuildToFolder = equicord.userSettings.folders.moveGuild.bind(equicord.userSettings.folders);
export const ungroupFolder = equicord.userSettings.folders.remove.bind(equicord.userSettings.folders);
