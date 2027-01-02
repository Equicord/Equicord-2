import { PermissionsBits } from "@utils/constants";
import { disconnectVoice, selfVoiceState, stopStream, toggleSelfDeaf, toggleSelfMute } from "@utils/native";

const { stores } = equicord;

export const UserStore = Object.freeze({ getCurrentUser: stores.me, getUser: stores.user });
export const NitroStore = Object.freeze({ getPremiumType: stores.premiumType });
export const SessionsStore = Object.freeze({ getSessionPlatforms: stores.sessionPlatforms });
export const GuildStore = Object.freeze({ getGuild: stores.guild, getGuilds: stores.guilds, getGuildSettings: stores.guildSettings });
export const UserGuildSettingsStore = Object.freeze({
    getGuildNotificationSettings: stores.guildNotificationSettings,
    isChannelMuted: stores.isChannelMuted,
    isMuted: (guildId: string) => stores.guildNotificationSettings(guildId)?.muted,
    getMessageNotifications: (guildId: string) => stores.guildNotificationSettings(guildId)?.messageNotifications,
    isSuppressEveryoneEnabled: (guildId: string) => stores.guildNotificationSettings(guildId)?.suppressEveryone,
    isSuppressRolesEnabled: (guildId: string) => stores.guildNotificationSettings(guildId)?.suppressRoles,
});
export const ChannelStore = Object.freeze({
    getChannel: stores.channel,
    getChannels: stores.channels,
    getDMFromUserId: stores.dmChannelId,
    isThreadMember: stores.threadMember,
});
export const JoinedThreadsStore = Object.freeze({
    /** Undefined until Phoenix supplies this account's thread notification settings. */
    isMuted(threadId: string): boolean | undefined {
        const muted = stores.channel(threadId)?.member?.muted;
        return typeof muted === "boolean" ? muted : undefined;
    },
});
export const ReadStateStore = Object.freeze({
    getReadState: stores.channelReadState,
    hasUnread: (channelId: string) => stores.channelReadState(channelId)?.unread,
    getMentionCount: (channelId: string) => stores.channelReadState(channelId)?.mentionCount,
    getUnreadCount(channelId: string): number | undefined {
        const value = stores.channelReadState(channelId)?.mountedUnread;
        return value?.estimated === false ? value.count : undefined;
    },
});
export const SelectedChannelStore = Object.freeze({ getChannelId: stores.activeChannelId });
export const WindowStore = Object.freeze({ isFocused: stores.windowFocused });
export const RelationshipStore = Object.freeze({
    getRelationship: stores.relationship,
    getFriends: stores.friends,
    getBlocked: stores.blocked,
    getPendingRequests: stores.pendingRequests,
});
export const VoiceStateStore = Object.freeze({ getVoiceStateForUser: stores.voiceState, getVoiceStatesForChannel: stores.voiceChannelUsers, getVoiceStates: stores.voiceStates });
export const PresenceStore = Object.freeze({
    getPresence: stores.presence,
    getPresenceByActivity: stores.presenceByActivity,
    getStatus: stores.status,
});
export const MessageStore = Object.freeze({ getMessage: stores.message, getMessages: stores.messages });
export const FrecencyStore = Object.freeze({ getCurrentValue: stores.frecency, load: stores.loadFrecency, setFavoriteGif: stores.setFavoriteGif });

function profileBase(userId: string, profile: Record<string, any>, badges: any[] | undefined) {
    return {
        userId,
        accentColor: profile.accent_color ?? null,
        badges: badges ?? [],
        banner: profile.banner ?? undefined,
        bio: profile.bio ?? undefined,
        pronouns: profile.pronouns ?? undefined,
        profileEffectId: profile.profile_effect?.id ?? undefined,
        themeColors: Array.isArray(profile.theme_colors) ? profile.theme_colors as [number, number] : undefined,
    };
}

export const UserProfileStore = Object.freeze({
    getUserProfile(userId: string) {
        const response = stores.profile(userId);
        if (!response?.user_profile) return null;
        return {
            ...profileBase(userId, response.user_profile, response.badges),
            premiumType: response.premium_type ?? undefined,
            premiumSince: response.premium_since ? new Date(response.premium_since) : null,
            premiumGuildSince: response.premium_guild_since ? new Date(response.premium_guild_since) : null,
            legacyUsername: response.legacy_username ?? undefined,
        };
    },
    getGuildMemberProfile(userId: string, guildId: string | undefined) {
        const response = guildId ? stores.profile(userId, guildId) : undefined;
        if (!response?.guild_member_profile) return null;
        return profileBase(userId, response.guild_member_profile, response.guild_badges);
    },
});
export const StreamerModeStore = Object.freeze({ get enabled() { return equicord.native.streamerMode?.() === true; } });
export const { DraftType } = equicord.commands;
export const DraftStore = Object.freeze({
    getDraft: (channelId: string, draftType: number) => draftType === DraftType.ChannelMessage ? equicord.composer.getDraft(channelId) : "",
    getDrafts: equicord.composer.getDrafts,
});
export const UploadAttachmentStore = Object.freeze({
    getUpload: equicord.commands.uploads.getUpload,
    getUploads: equicord.commands.uploads.getUploads,
    getFirstUpload: equicord.commands.uploads.getFirstUpload,
    getUploadCount: equicord.commands.uploads.getUploadCount,
});
export const UploadManager = Object.freeze({ clearAll: equicord.commands.uploads.clearAll });
export const MediaEngineStore = Object.freeze({
    isSelfMute: () => {
        const state = selfVoiceState?.();
        return Boolean(state?.mute || state?.deaf);
    },
    isSelfDeaf: () => Boolean(selfVoiceState?.()?.deaf),
});
export const VoiceActions = Object.freeze({
    toggleSelfMute: () => toggleSelfMute?.() ?? false,
    toggleSelfDeaf: () => toggleSelfDeaf?.() ?? false,
    disconnect: () => disconnectVoice?.() ?? false,
    stopStream: (channelId: string) => stopStream?.(channelId) ?? false,
});

const ALL_PERMISSIONS = (1n << 64n) - 1n;
const THREAD_TYPES = new Set([10, 11, 12]);

function toBits(value: unknown): bigint {
    try {
        return BigInt(String(value ?? 0));
    } catch {
        return 0n;
    }
}

function computePermissions(context: Record<string, any>, userId?: string, rolesOrGuild?: Record<string, any> | readonly string[]): bigint | undefined {
    const fallbackRoles = Array.isArray(rolesOrGuild) ? rolesOrGuild : undefined;
    const snapshot = Array.isArray(rolesOrGuild) ? undefined : rolesOrGuild as Record<string, any> | undefined;
    const isChannel = typeof context.type === "number";
    const guildId = isChannel ? context.guild_id : context.id;
    const guild = typeof guildId === "string" ? (snapshot?.id === guildId ? snapshot : stores.guild(guildId)) : undefined;
    const uid = userId ?? stores.me()?.id;
    if (!guild || !uid) return undefined;
    // A thread inherits channel overwrites. A missing or stale parent cannot
    // establish access, even if the guild itself is already hydrated.
    let source = context;
    if (isChannel && THREAD_TYPES.has(context.type)) {
        const parent = context.parent_id && stores.channel(context.parent_id);
        if (!parent || parent.guild_id !== guildId) return undefined;
        source = parent;
    }
    if (String(guild.owner_id ?? "") === uid) return ALL_PERMISSIONS;

    const member = (Array.isArray(guild.members) ? guild.members : [])
        .find((m: any) => String(m?.user?.id ?? m?.user_id ?? "") === uid);
    const roles: any[] = Array.isArray(guild.roles) ? guild.roles : [];
    const everyone = roles.find(r => String(r?.id ?? "") === guildId);
    const assigned = member?.roles ?? fallbackRoles;
    if (!everyone || !Array.isArray(assigned)) return undefined;
    const assignedIds = new Set<string>(assigned.map(String));
    const roleIds = new Set<string>();
    let perms = toBits(everyone.permissions);
    for (const role of roles) {
        const id = String(role?.id ?? "");
        if (!assignedIds.has(id) || role?.permissions == null) continue;
        roleIds.add(id);
        perms |= toBits(role.permissions);
    }
    if ((perms & PermissionsBits.ADMINISTRATOR) !== 0n) return ALL_PERMISSIONS;
    // Member assignments and the guild's role list can arrive separately.
    // A missing role can still grant access or affect an overwrite.
    if (everyone.permissions == null || roleIds.size !== assignedIds.size) return undefined;
    if (!isChannel) return perms;

    const overwrites: any[] = Array.isArray(source.permission_overwrites) ? source.permission_overwrites : [];
    const everyoneOw = overwrites.find(ow => String(ow?.id ?? "") === guildId);
    if (everyoneOw) perms = (perms & ~toBits(everyoneOw.deny)) | toBits(everyoneOw.allow);

    let roleAllow = 0n;
    let roleDeny = 0n;
    for (const ow of overwrites) {
        const id = String(ow?.id ?? "");
        if (id === guildId || !roleIds.has(id) || (ow.type !== 0 && ow.type !== "role")) continue;
        roleAllow |= toBits(ow.allow);
        roleDeny |= toBits(ow.deny);
    }
    perms = (perms & ~roleDeny) | roleAllow;

    const memberOw = overwrites.find(ow => String(ow?.id ?? "") === uid && (ow.type === 1 || ow.type === "member"));
    if (memberOw) perms = (perms & ~toBits(memberOw.deny)) | toBits(memberOw.allow);
    return perms;
}

function can(permission: bigint, context: Record<string, any> | undefined, userId?: string): boolean {
    const perms = context && computePermissions(context, userId);
    return perms !== undefined && (perms & permission) === permission;
}

export const PermissionStore = Object.freeze({ can, computePermissions });
