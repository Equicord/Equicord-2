import { definePluginSettings, PlainSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { registerStyle } from "@api/Styles";
import { Devs, EquicordDevs } from "@utils/constants";
import { getDebugInfo } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

function isDecorEnabled(): boolean {
    try {
        return Boolean(getDebugInfo?.()?.enabledPlugins?.includes("Decor"));
    } catch {
        return false;
    }
}

function sectionHeader(title: string): Equicord.UiNode {
    return {
        type: "stack",
        gap: 4,
        children: [
            { type: "divider" },
            { type: "heading", title },
        ],
    };
}

const settings = definePluginSettings({
    userProfileHeader: {
        type: OptionType.COMPONENT,
        description: "User Profile",
        render(): Equicord.UiNode { return sectionHeader("User Profile"); },
    },
    removeAvatarDecoration: {
        type: OptionType.BOOLEAN,
        description: "Remove avatar decorations. This is/will be disabled if Decor is enabled.",
        default: false,
        restartNeeded: true,
        onChange() {
            decorActive = isDecorEnabled();
        },
        disabled: () => isDecorEnabled(),
    },
    removeNameplate: {
        type: OptionType.BOOLEAN,
        description: "Hide other users' nameplates.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeOwnNameplate: {
        type: OptionType.BOOLEAN,
        description: "Hide my nameplate in the user area.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeProfileEffect: {
        type: OptionType.BOOLEAN,
        description: "Remove profile animation effects on open.",
        default: true,
        restartNeeded: true,
    },
    removeProfileFrame: {
        type: OptionType.BOOLEAN,
        description: "Remove profile frames.",
        default: true,
        restartNeeded: true,
    },
    removeClanTag: {
        type: OptionType.BOOLEAN,
        description: "Remove clan tags.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeDisplayNameStyles: {
        type: OptionType.BOOLEAN,
        description: "Remove animated/styled display names in the member list.",
        default: true,
        restartNeeded: true,
    },
    alwaysShowUsername: {
        type: OptionType.BOOLEAN,
        description: "Always show username instead of status.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    accessibilityNotice: {
        type: OptionType.COMPONENT,
        description: "Accessibility notice",
        render(): Equicord.UiNode {
            return {
                type: "notice",
                icon: "icons/CircleInformation.svg",
                color: "info",
                text: "Discord already has a built-in username style option in Accessibility settings.",
            };
        },
    },
    friendsListHeader: {
        type: OptionType.COMPONENT,
        description: "Above Friends/DMs List",
        render(): Equicord.UiNode { return sectionHeader("Above Friends/DMs List"); },
    },
    removeShopAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Hide Nitro and Shop above the DM list.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeQuestsAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Remove quests above DMs list.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeLibraryAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Remove library above DMs list.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeFamilyCenterAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Remove family center above DMs list.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    miscHeader: {
        type: OptionType.COMPONENT,
        description: "Misc",
        render(): Equicord.UiNode { return sectionHeader("Misc"); },
    },
    removeServerBoostInfo: {
        type: OptionType.BOOLEAN,
        description: "Remove server boost info above channel list.",
        default: true,
        restartNeeded: true,
    },
    removeBillingSettings: {
        type: OptionType.BOOLEAN,
        description: "Remove billing settings.",
        default: true,
        restartNeeded: false,
    },
    removeGiftButton: {
        type: OptionType.BOOLEAN,
        description: "Remove gift button.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeUnavailableEmojiPicker: {
        type: OptionType.BOOLEAN,
        description: "Remove unavailable categories from the emoji picker.",
        default: true,
        restartNeeded: true,
    },
    removeAudioMenus: {
        type: OptionType.BOOLEAN,
        description: "Remove menus next to mute and deafen buttons.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeButtonTooltips: {
        type: OptionType.BOOLEAN,
        description: "Remove button tooltips.",
        default: false,
        restartNeeded: true,
    },
    removeAccountPopoutBadges: {
        type: OptionType.BOOLEAN,
        description: "Remove badges from the account popout.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeAccountPopoutOrbs: {
        type: OptionType.BOOLEAN,
        description: "Remove orbs from the account popout.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeInvisibleWarning: {
        type: OptionType.BOOLEAN,
        description: "Remove the invisible status warning from the account popout.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
});

let decorActive = false;

function declutterUser(user: any): boolean {
    if (!user || typeof user !== "object") return false;
    let changed = false;

    if (settings.store.removeAvatarDecoration && !decorActive && user.avatar_decoration_data) {
        user.avatar_decoration_data = null;
        changed = true;
    }
    if (settings.store.removeProfileFrame) {
        if (user.profile_frame) {
            user.profile_frame = null;
            changed = true;
        }
        if (user.collectibles?.profile_frame) {
            user.collectibles = { ...user.collectibles, profile_frame: null };
            changed = true;
        }
    }
    if (settings.store.removeDisplayNameStyles && user.display_name_styles) {
        user.display_name_styles = null;
        changed = true;
    }
    if (settings.store.removeProfileEffect) {
        if (user.profile_effect) {
            user.profile_effect = null;
            changed = true;
        }
        if (user.collectibles?.profile_effect) {
            user.collectibles = { ...user.collectibles, profile_effect: null };
            changed = true;
        }
    }
    return changed;
}

function declutterMember(member: any): boolean {
    if (!member || typeof member !== "object") return false;
    let changed = false;
    if (member.user && declutterUser(member.user)) changed = true;
    if (settings.store.removeAvatarDecoration && !decorActive && member.avatar_decoration_data) {
        member.avatar_decoration_data = null;
        changed = true;
    }
    if (settings.store.removeProfileFrame && member.collectibles?.profile_frame) {
        member.collectibles = { ...member.collectibles, profile_frame: null };
        changed = true;
    }
    if (settings.store.removeDisplayNameStyles && member.display_name_styles) {
        member.display_name_styles = null;
        changed = true;
    }
    return changed;
}

function declutterGuild(guild: any): boolean {
    if (!guild || typeof guild !== "object") return false;
    let changed = false;
    if (settings.store.removeServerBoostInfo && guild.premium_progress_bar_enabled) {
        guild.premium_progress_bar_enabled = false;
        changed = true;
    }
    if (Array.isArray(guild.members)) {
        for (const m of guild.members) {
            if (declutterMember(m)) changed = true;
        }
    }
    return changed;
}

function declutterPayload(data: any, event: string): boolean {
    if (!data || typeof data !== "object") return false;
    let changed = false;

    if (event === "READY") {
        if (declutterUser(data.user)) changed = true;
        if (Array.isArray(data.users)) {
            for (const u of data.users) if (declutterUser(u)) changed = true;
        }
        if (Array.isArray(data.guilds)) {
            for (const g of data.guilds) if (declutterGuild(g)) changed = true;
        }
        return changed;
    }

    if (event === "GUILD_CREATE" || event === "GUILD_UPDATE") {
        return declutterGuild(data);
    }

    if (event === "MESSAGE_CREATE" || event === "MESSAGE_UPDATE") {
        if (declutterUser(data.author)) changed = true;
        if (declutterMember(data.member)) changed = true;
        if (Array.isArray(data.mentions)) {
            for (const u of data.mentions) if (declutterUser(u)) changed = true;
        }
        return changed;
    }

    if (event === "GUILD_MEMBER_ADD" || event === "GUILD_MEMBER_UPDATE") {
        return declutterMember(data);
    }

    if (event === "GUILD_MEMBERS_CHUNK" && Array.isArray(data.members)) {
        for (const m of data.members) if (declutterMember(m)) changed = true;
        return changed;
    }

    if (event === "READY_SUPPLEMENTAL") {
        if (Array.isArray(data.merged_members)) {
            for (const list of data.merged_members) {
                if (Array.isArray(list)) {
                    for (const m of list) if (declutterMember(m)) changed = true;
                }
            }
        }
        return changed;
    }

    if (event === "GUILD_MEMBER_LIST_UPDATE" && Array.isArray(data.ops)) {
        for (const op of data.ops) {
            if (op?.item?.member && declutterMember(op.item.member)) changed = true;
            if (Array.isArray(op?.items)) {
                for (const item of op.items) {
                    if (item?.member && declutterMember(item.member)) changed = true;
                }
            }
        }
        return changed;
    }

    if (event === "USER_UPDATE" || event === "PRESENCE_UPDATE") {
        if (declutterUser(data.user ?? data)) changed = true;
        return changed;
    }

    return false;
}

let removeStyle: (() => void) | undefined;

function updateStyles() {
    const options = settings.store;
    const hidden = [
        options.removeNameplate && "#dm-plate",
        options.removeClanTag && "#dm-tag, #friend-tag, #mf-tag",
        options.removeShopAboveDms && "#dm-nitro-row, #dm-shop-row, #dm-shop-row-item",
        options.removeQuestsAboveDms && "#dm-quests",
        options.removeLibraryAboveDms && "#dm-library-link",
        options.removeFamilyCenterAboveDms && "#dm-family-center-link",
        options.removeInvisibleWarning && "#acct-status-caution",
        options.removeAudioMenus && "#mute-chevron, #deafen-chevron",
        options.removeAccountPopoutBadges && options.removeAccountPopoutOrbs && "#account-inventory-menu",
        options.removeAccountPopoutBadges && "#account-badges-list-item",
        options.removeAccountPopoutOrbs && "#account-orbs-list-item",
    ].filter(Boolean);
    removeStyle?.();
    const rules = hidden.length ? [hidden.join(", ") + " { display: none; }"] : [];
    // Keep native layout nodes mounted. Removing the gift node breaks composer prepaint.
    const collapsed = "{ opacity: 0; width: 0px; max-width: 0px; pointer-events: none; }";
    if (options.removeGiftButton) rules.push("#composer-scroller > * > * > * > * > #mana-node " + collapsed);
    if (options.removeClanTag) {
        rules.push("#member-tag, #profile-tag " + collapsed);
        for (const parent of ["#msg", "#profile-modal #el > * >"]) {
            rules.push(`${parent} #mana-tracked-hover, ${parent} #el[data-native-hover-content] ` + collapsed);
        }
    }
    if (options.removeNameplate) rules.push("#member-list #el[data-native-absolute] { opacity: 0; }");
    if (options.removeOwnNameplate) rules.push("#account-row > #el[data-native-absolute] { opacity: 0; }");
    if (options.alwaysShowUsername) {
        const username = UserStore.getCurrentUser()?.username;
        if (username) rules.push(`#account-trigger #mana-node { content: ${JSON.stringify(username)}; }`);
    }
    removeStyle = rules.length ? registerStyle("declutter", rules.join("\n")) : undefined;
}

definePlugin({
    name: "Declutter",
    description: "Cleans up Discord by removing non-essential UI elements like profile effects, shop tabs, boosts, and more.",
    tags: ["Appearance", "Customisation"],
    authors: [EquicordDevs.Leon135, Devs.prism, Devs.Kyuuhachi, Devs.SomeAspy],
    settings,

    start() {
        decorActive = isDecorEnabled();
        if (decorActive && settings.store.removeAvatarDecoration) {
            settings.store.removeAvatarDecoration = false;
        }
        if (PlainSettings.plugins.Declutter?.removeOwnNameplate === undefined) {
            settings.plain.removeOwnNameplate = settings.store.removeNameplate;
        }
        updateStyles();
    },

    stop() {
        decorActive = false;
        removeStyle?.();
        removeStyle = undefined;
    },

    gatewayBefore: {
        READY(data) { if (declutterPayload(data, "READY")) return data; },
        READY_SUPPLEMENTAL(data) { if (declutterPayload(data, "READY_SUPPLEMENTAL")) return data; },
        GUILD_CREATE(data) { if (declutterPayload(data, "GUILD_CREATE")) return data; },
        GUILD_UPDATE(data) { if (declutterPayload(data, "GUILD_UPDATE")) return data; },
        MESSAGE_CREATE(data) { if (declutterPayload(data, "MESSAGE_CREATE")) return data; },
        MESSAGE_UPDATE(data) { if (declutterPayload(data, "MESSAGE_UPDATE")) return data; },
        GUILD_MEMBER_ADD(data) { if (declutterPayload(data, "GUILD_MEMBER_ADD")) return data; },
        GUILD_MEMBER_UPDATE(data) { if (declutterPayload(data, "GUILD_MEMBER_UPDATE")) return data; },
        GUILD_MEMBERS_CHUNK(data) { if (declutterPayload(data, "GUILD_MEMBERS_CHUNK")) return data; },
        GUILD_MEMBER_LIST_UPDATE(data) { if (declutterPayload(data, "GUILD_MEMBER_LIST_UPDATE")) return data; },
        USER_UPDATE(data) { if (declutterPayload(data, "USER_UPDATE")) return data; },
        PRESENCE_UPDATE(data) { if (declutterPayload(data, "PRESENCE_UPDATE")) return data; },
    },

    gateway: {
        READY: updateStyles,
        USER_UPDATE: updateStyles,
    },
});
