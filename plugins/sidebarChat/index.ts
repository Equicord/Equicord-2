import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { addHeaderBarButton, updateHeaderBarButton } from "@api/HeaderBar";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import * as Storage from "@api/Storage";
import { ChannelStore, PermissionStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { closeSearch, search } from "@utils/channelSearch";
import { Devs, EquicordDevs, PermissionsBits } from "@utils/constants";
import { openChannel, setSidebarChat, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

import { english, labelsFor } from "./locales";
import { pinActions, pinSettings, startPin, stopPin } from "./alwaysOnTop";

let removeHeader: (() => void) | undefined;
let headerInstance: string | undefined;
const headerId = "sidebar-message-search";
const searchLabel = () => equicord.userSettings.nativeLabels({ common: ["Search"] }).Search ?? "Search";

let labels = english;
let removeLocale: (() => void) | undefined;

function refreshLocale() {
    if (removeHeader) equicord.ui.headerBar.update(headerId, { label: searchLabel() });
    const locale = equicord.userSettings.getSetting<string>("localization", "locale") ?? "en-US";
    const next = labelsFor(locale);
    if (labels === next) return;
    labels = next;
    if (removeButton) updateHeaderBarButton(button, { tooltip: active ? labels.close : labels.open });
    if (removeSwap) updateHeaderBarButton("sidebar-chat-swap", { tooltip: labels.swap });
    if (removeParent) updateHeaderBarButton("sidebar-chat-parent", { tooltip: labels.parent });
}

const settings = definePluginSettings({
    ...pinSettings,
    persistSidebar: {
        type: OptionType.BOOLEAN,
        get displayName() { return labels.persist; },
        get description() { return labels.description; },
        default: true,
        onChange(value: boolean) {
            if (value) persistTarget();
            else Storage.delete("channels");
        },
    },
});

const button = "sidebar-chat";
let active = "";
let previous = "";
let account = "";
let savedChannel = "";
let targetGuild = "";
// True while Phoenix shows the sidebar pane for the active target.
let shown = false;
let mainChannel: string | null = null;
let request = 0;
let removeButton: (() => void) | undefined;
let removeSwap: (() => void) | undefined;
let removeParent: (() => void) | undefined;

function remember(channelId: string) {
    if (!channelId) targetGuild = "";
    if (!account || savedChannel === channelId) return;
    // A temporary unmount still needs a target when disk persistence is off.
    savedChannel = channelId;
    if (settings.store.persistSidebar) persistTarget();
}

function persistTarget() {
    if (!account) return;
    const channels = Storage.get<Record<string, string>>("channels", {});
    if (savedChannel) channels[account] = savedChannel;
    else delete channels[account];
    Storage.set("channels", channels);
}

// Phoenix mounts a ChatPaneView in this slot. The parent list needs ForumPage,
// while individual forum and media posts are ordinary thread conversations.
function isForumParent(channel: ReturnType<typeof ChannelStore.getChannel>) {
    return channel?.type === 15 || channel?.type === 16;
}

function isThread(type: number) {
    return type === 10 || type === 11 || type === 12;
}

function canView(channel: ReturnType<typeof ChannelStore.getChannel>) {
    if (!channel || isForumParent(channel)) return undefined;
    if (channel.type === 1 || channel.type === 3) return true;
    if (channel.type === 4 || channel.type === 14) return false;
    if (!channel.guild_id) return undefined;
    const permissions = PermissionStore.computePermissions(channel);
    if (permissions === undefined) return undefined;
    if (!(permissions & PermissionsBits.VIEW_CHANNEL)) return false;
    if (channel.type === 12 && !(permissions & PermissionsBits.MANAGE_THREADS)) return ChannelStore.isThreadMember(channel.id);
    return true;
}

function select(channelId: string, visible = false, persist = true) {
    request++;
    if (active && active !== channelId) previous = active;
    active = channelId;
    shown = visible;
    if (persist) remember(active);
    updateHeaderBarButton(button, {
        icon: visible ? "icons/PanelClosed.svg" : "icons/PanelOpen.svg",
        tooltip: active ? labels.close : labels.open,
        active: visible,
        color: visible ? "brand" : "default",
    });
    const canSwap = visible && openChannel && !(mainChannel && isForumParent(ChannelStore.getChannel(mainChannel)));
    if (canSwap && !removeSwap) {
        removeSwap = addHeaderBarButton("sidebar-chat-swap", {
            icon: "icons/ArrowsLeftRight.svg",
            tooltip: labels.swap,
            onClick: swap,
        });
    } else if (!canSwap) {
        removeSwap?.();
        removeSwap = undefined;
    }
    const canParent = visible && openChannel && !!forumParent(active);
    if (canParent && !removeParent) {
        removeParent = addHeaderBarButton("sidebar-chat-parent", {
            icon: "icons/LinkExternalSmall.svg",
            tooltip: labels.parent,
            onClick: openParent,
        });
    } else if (!canParent) {
        removeParent?.();
        removeParent = undefined;
    }
}

// A forum or media post can show its parent list in the main pane. The list itself
// cannot live in the sidebar, so this is the only way to navigate back to it.
function forumParent(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    const parentId = channel && isThread(channel.type) ? channel.parent_id : undefined;
    return parentId && isForumParent(ChannelStore.getChannel(parentId)) ? parentId : undefined;
}

function openParent() {
    const parentId = active && forumParent(active);
    const parent = parentId ? ChannelStore.getChannel(parentId) : undefined;
    if (parent && openChannel && canView(parent) !== false) openChannel(parent.id, parent.guild_id);
}

function open(channelId: string, main = mainChannel, notify = true, channel = ChannelStore.getChannel(channelId)) {
    if (notify && isForumParent(channel)) {
        showToast?.(labels.forum);
        return;
    }
    if (!channelId || !channel || !removeButton || !account || !canView(channel)) return;
    const kind = main ? ChannelStore.getChannel(main)?.type : undefined;
    // Phoenix owns the call chat and cannot show the main conversation twice.
    if (main === channelId || kind === 2 || kind === 13) {
        if (active) setSidebarChat?.(null);
        // The main pane moving onto a visible sidebar target explains itself too.
        const displaced = shown;
        targetGuild = channel.guild_id ?? "";
        select(channelId);
        if (notify || displaced) showToast?.(labels.pending);
        return;
    }
    if (!setSidebarChat?.(channelId)) {
        showToast?.(labels.unavailable, "warning");
        return;
    }
    targetGuild = channel.guild_id ?? "";
    select(channelId, true);
}

function close() {
    setSidebarChat?.(null);
    select("");
}

function swap() {
    const main = mainChannel;
    const target = ChannelStore.getChannel(active);
    if (!main || !target || !canView(target) || !canView(ChannelStore.getChannel(main)) || main === active) return;
    if (openChannel?.(active, target.guild_id)) open(main, active);
}

async function openForUser(userId: string) {
    const cached = ChannelStore.getDMFromUserId(userId);
    if (cached) return open(cached);

    const pending = ++request;
    const response = await RestAPI.post<{ id: string; type: number; }>({
        url: "/users/@me/channels",
        body: { recipient_id: userId },
    }).catch(() => undefined);
    if (pending !== request || account !== UserStore.getCurrentUser()?.id) return;
    if (response?.body?.id && response.body.type === 1) open(response.body.id, mainChannel, true, response.body);
    else showToast?.(labels.dmError, "warning");
}

const channelMenu: NavContextMenuPatchCallback = (children, { channelId }) => {
    if (!channelId) return;
    const channel = ChannelStore.getChannel(channelId);
    if (!canView(channel)) return;
    const selected = active === channelId;
    children.push([{
        id: `${button}-channel`,
        label: selected ? labels.close : labels.open,
        onClick() {
            if (!selected) open(channelId);
            else if (active === channelId) close();
        },
    }]);
};

function restore() {
    if (active || !savedChannel) return;
    const channel = ChannelStore.getChannel(savedChannel);
    // A guild can disappear before the first mount or permission snapshot.
    if (channel?.guild_id) targetGuild = channel.guild_id;
    if (mainChannel) open(savedChannel, mainChannel, false, channel);
}

// A cached toolbar can precede both the native workspace and its permission data.
// Only retry a pending restore for the current conversation.
function retryRestore({ channelId }: { channelId: string; }) {
    if (active || !savedChannel || channelId !== SelectedChannelStore.getChannelId()) return;
    mainChannel = channelId;
    restore();
}

function forget({ id }: { id: string; }) {
    forgetDeleted(channelId => channelId === id);
}

function forgetDeleted(deleted: (id: string) => boolean) {
    const affected = (target: string) => {
        if (!target) return false;
        if (deleted(target)) return true;
        // Deleting a category leaves its channels intact. Threads need their parent.
        const channel = ChannelStore.getChannel(target);
        return !!channel?.parent_id && isThread(channel.type) && deleted(channel.parent_id);
    };
    if (affected(active)) close();
    if (affected(previous)) previous = "";
    if (affected(savedChannel)) remember("");
}

function suspend() {
    setSidebarChat?.(null);
    select("", false, false);
    previous = "";
}

function recheck() {
    // A pane can be suspended when a membership or permission update
    // arrives. Revoke a denied target even before the next mount.
    const target = active || savedChannel;
    if (target) {
        const allowed = canView(ChannelStore.getChannel(target));
        if (allowed === false) forget({ id: target });
        else if (active && allowed === undefined) suspend();
        else if (!active && allowed) restore();
    }
    if (previous && canView(ChannelStore.getChannel(previous)) === false) previous = "";
}

function reopen() {
    if (!active) return restore();
    recheck();
    if (active) open(active, mainChannel, false);
}

function syncAccount() {
    const id = UserStore.getCurrentUser()?.id ?? "";
    if (account !== id) {
        if (account) mainChannel = null;
        select("", false, false);
        previous = "";
        targetGuild = "";
        account = id;
        savedChannel = account && settings.store.persistSidebar
            ? Storage.get<Record<string, string>>("channels", {})[account] ?? ""
            : "";
    }
    if (active) recheck();
    else restore();
}

function channelAvailable({ id }: { id: string; }) {
    if (!active && savedChannel && (id === savedChannel || ChannelStore.getChannel(savedChannel)?.parent_id === id)) restore();
}

function guildSnapshot({ id, partial_updates }: { id: string; partial_updates?: { deleted_channel_ids?: string[]; }; }) {
    const deleted = partial_updates?.deleted_channel_ids;
    if (Array.isArray(deleted)) {
        if (targetGuild === id) forgetDeleted(channelId => deleted.includes(channelId) && !ChannelStore.getChannel(channelId));
        else if (previous && deleted.includes(previous) && !ChannelStore.getChannel(previous)) previous = "";
    }
    guildChanged({ guild_id: id });
}

function guildChanged({ guild_id }: { guild_id: string; }) {
    if (ChannelStore.getChannel(active || savedChannel)?.guild_id !== guild_id) return;
    targetGuild = guild_id;
    recheck();
}

definePlugin({
    name: "SidebarChat",
    description: "Open a channel or direct message beside the current chat.",
    tags: ["Appearance", "Chat", "Servers"],
    authors: [Devs.Joona, EquicordDevs.justjxke],
    settings,
    contextMenus: {
        "user-context": (children, context) => {
            const { userId, channelId } = context;
            // The DM list can supply Close DM without a Profile action.
            if (channelId && ChannelStore.getChannel(channelId)?.type === 1
                && (!userId || ChannelStore.getDMFromUserId(userId) === channelId)) {
                return channelMenu(children, context);
            }
            if (!userId || userId === UserStore.getCurrentUser()?.id) return;
            children.push([{
                id: `${button}-user`,
                label: labels.open,
                onClick: () => void openForUser(userId),
            }]);
        },
        "channel-context": channelMenu,
        "thread-context": channelMenu,
        "gdm-context": channelMenu,
    },
    toolboxActions() {
        return { [labels.previous]: () => open(previous), ...pinActions(settings.store) };
    },
    start() {
        refreshLocale();
        headerInstance = equicord.commands.generateId();
        const header = { location: "sidebartoolbar" as const, label: searchLabel(), instance: headerInstance };
        removeHeader = equicord.ui.headerBar.add(headerId, header);
        removeLocale = equicord.userSettings.onChange(refreshLocale);
        removeButton = addHeaderBarButton(button, {
            icon: "icons/PanelOpen.svg",
            tooltip: labels.open,
            onClick({ channelId }) {
                if (active) close();
                else open(previous || channelId || "");
            },
        });
        mainChannel = SelectedChannelStore.getChannelId() ?? null;
        syncAccount();
        startPin(settings.store.alwaysOnTop);
    },
    stop() {
        request++;
        stopPin();
        headerInstance = undefined;
        removeHeader?.();
        removeHeader = undefined;
        closeSearch();
        if (active) setSidebarChat?.(null);
        removeLocale?.();
        removeLocale = undefined;
        removeButton?.();
        removeSwap?.();
        removeParent?.();
        removeButton = removeSwap = removeParent = undefined;
        active = previous = account = savedChannel = targetGuild = "";
        shown = false;
        mainChannel = null;
    },
    gateway: {
        "equicord:sidebar-chat-search"({ channelId, sidebarMount, instance }: {
            channelId: string;
            sidebarMount: string;
            instance: string;
        }) {
            if (instance && instance === headerInstance && sidebarMount) search(channelId, sidebarMount);
        },
        "equicord:sidebar-chat-unavailable"({ channelId }: { channelId: string; }) {
            if (channelId === active) suspend();
        },
        "equicord:sidebar-chat-closed"({ channelId }: { channelId: string; }) {
            if (channelId === active) select("");
        },
        "equicord:sidebar-chat-occupancy"({ channelId, occupied }: { channelId: string; occupied: boolean; }) {
            if (channelId !== active) return;
            // Leave the saved conversation intact while Phoenix shows a native thread.
            if (occupied) select(channelId, false, false);
            else if (mainChannel) reopen();
        },
        "equicord:channel-mounted"({ channelId }: { channelId: string; }) {
            mainChannel = channelId;
            reopen();
        },
        "equicord:channel-unmounted"({ channelId }: { channelId: string; }) {
            if (mainChannel === channelId) mainChannel = null;
        },
        "equicord:channel-select": retryRestore,
        "equicord:channel-hydrated": retryRestore,
        "equicord:guild-hydrated"({ guildId }: { guildId: string; }) {
            if (!active && savedChannel) guildChanged({ guild_id: guildId });
        },
        READY() {
            refreshLocale();
            syncAccount();
        },
        USER_UPDATE: syncAccount,
        READY_SUPPLEMENTAL: restore,
        CHANNEL_CREATE: channelAvailable,
        THREAD_CREATE: channelAvailable,
        CHANNEL_DELETE: forget,
        THREAD_DELETE: forget,
        THREAD_MEMBER_UPDATE: recheck,
        THREAD_MEMBERS_UPDATE: recheck,
        THREAD_LIST_SYNC: guildChanged,
        CHANNEL_UPDATE: recheck,
        THREAD_UPDATE: recheck,
        GUILD_CREATE: guildSnapshot,
        GUILD_UPDATE: guildSnapshot,
        GUILD_DELETE({ id, unavailable }) {
            if (previous && !ChannelStore.getChannel(previous)) previous = "";
            if (targetGuild !== id) return;
            if (!unavailable) forget({ id: active || savedChannel });
            else if (active) suspend();
        },
        GUILD_MEMBERS_CHUNK({ guild_id, members }) {
            if ((active || savedChannel) && members?.some((member: { user?: { id?: string; }; user_id?: string; }) =>
                (member.user?.id ?? member.user_id) === account)) guildChanged({ guild_id });
        },
        GUILD_ROLE_CREATE: guildChanged,
        GUILD_ROLE_UPDATE: guildChanged,
        GUILD_ROLE_DELETE: guildChanged,
        GUILD_MEMBER_REMOVE({ guild_id, user }) {
            if (!account || user?.id !== account) return;
            if (previous && ChannelStore.getChannel(previous)?.guild_id === guild_id) previous = "";
            if (targetGuild === guild_id) forget({ id: active || savedChannel });
        },
        GUILD_MEMBER_UPDATE({ guild_id, user }) {
            if (user?.id === account) guildChanged({ guild_id });
        },
    },
});
