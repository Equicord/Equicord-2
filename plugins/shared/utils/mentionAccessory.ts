import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { createNativeRuleSet } from "@api/MessageRules";
import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { addUserMentionAvatar, addUserMentionStyle, showRoleMentionIcons } from "@api/UserMentions";
import { getCachedUser } from "@api/Users";
import { log } from "@utils/Logger";

interface Role {
    id: string;
    name?: string;
    icon?: string;
    position: number;
    color?: number;
    colors?: { primary_color?: number; };
}

function roleColor(role?: Role) {
    const value = role?.colors?.primary_color || role?.color;
    if (value && Number.isInteger(value) && value > 0 && value <= 0xffffff) return "#" + value.toString(16).padStart(6, "0");
}

export function defaultAvatarIndex(userId: string): number {
    if (!/^\d+$/.test(userId)) return 0;
    try {
        return Number((BigInt(userId) >> 22n) % 6n);
    } catch {
        return 0;
    }
}

export function avatarUrlFor(userId: string, mentionObj?: Record<string, any>, guildId?: string): { name: string; url: string } {
    const cached = UserStore.getUser(userId);
    const nativeUser = getCachedUser(userId);
    const name = String(
        mentionObj?.member?.nick
        || mentionObj?.global_name
        || mentionObj?.username
        || cached?.global_name
        || cached?.username
        || nativeUser?.globalName
        || nativeUser?.username
        || userId,
    );
    const guildAvatar = guildId && mentionObj?.member?.avatar ? String(mentionObj.member.avatar) : null;
    if (guildAvatar && guildId) {
        return {
            name,
            url: `https://cdn.discordapp.com/guilds/${guildId}/users/${userId}/avatars/${guildAvatar}.${guildAvatar.startsWith("a_") ? "gif" : "png"}?size=256`,
        };
    }
    const hash = mentionObj?.avatar
        ? String(mentionObj.avatar)
        : (cached?.avatar ? String(cached.avatar) : (nativeUser?.avatar ?? null));
    const url = hash
        ? `https://cdn.discordapp.com/avatars/${userId}/${hash}.${hash.startsWith("a_") ? "gif" : "png"}?size=256`
        : `https://cdn.discordapp.com/embed/avatars/${defaultAvatarIndex(userId)}.png`;
    return { name, url };
}

// The native renderers allow 256 rules per plugin. Keep the most recently rendered ones.
const MAX_RULES = 256;
const AVATAR_HASH = /^(?:a_)?[0-9a-f]{32}$/i;

function mentionedUsers(text: string) {
    const ids = new Set<string>();
    for (const match of text.replace(/`{3}[\s\S]*?(?:`{3}|$)|`[^`\n]*`/g, "").matchAll(/<@!?(\d{17,20})>/g)) {
        if (match.input[match.index - 1] !== "\\") ids.add(match[1]);
    }
    return ids;
}

function topRoleColor(roles: Role[], memberRoles: unknown, guildId: string) {
    if (!Array.isArray(memberRoles)) return;
    let top: Role | undefined;
    for (const r of roles) {
        if (r.id !== guildId && memberRoles.includes(r.id) && roleColor(r) && (!top || r.position > top.position)) top = r;
    }
    return roleColor(top);
}

type MentionRule = Equicord.UserMentionAvatar | Equicord.UserMentionStyle;

/**
 * Register native inline mention rules for the users mentioned in each rendered message.
 * Phoenix keeps the mention span, its text, hit testing and profile action. Historical and
 * live rows register through the same render pass. Returns a disposer.
 */
export function addNativeMentionRules(owner: "MentionAvatars" | "RoleColorEverywhere", enabled: () => boolean = () => true) {
    const avatars = owner === "MentionAvatars";
    const rules = createNativeRuleSet<MentionRule>({
        owner,
        limit: MAX_RULES,
        scope: "account",
        add: avatars
            ? (id, rule) => addUserMentionAvatar({ ...rule, id } as Equicord.UserMentionAvatar)
            : (id, rule) => addUserMentionStyle({ ...rule, id } as Equicord.UserMentionStyle),
    });
    let disposeRoles: (() => void) | undefined;
    if (avatars) {
        try {
            disposeRoles = showRoleMentionIcons(owner);
        } catch (e) {
            log.warn(`${owner}: native role mention icons are unavailable: ${e instanceof Error ? e.message : e}`);
        }
    }
    const observer = `${owner}NativeMentions`;
    addMessageAccessory(observer, ({ message, channel, channelId }) => {
        const text = message.content;
        if (rules.unavailable || !enabled() || typeof text !== "string" || !text.includes("<@")) return null;
        const guildId: string | undefined = message.guild_id ?? channel?.guild_id ?? ChannelStore.getChannel(channelId)?.guild_id;
        const guild = guildId ? GuildStore.getGuild(guildId) : undefined;
        const roles: Role[] = Array.isArray(guild?.roles) ? guild.roles : [];
        const users: any[] = Array.isArray(message.mentions) ? message.mentions : [];
        for (const userId of mentionedUsers(text)) {
            const mention = users.find(user => user?.id === userId);
            const stored = guild?.members?.find((m: any) => (m.user?.id ?? m.user_id) === userId);
            const member = { ...stored, ...mention?.member };
            const scoped = `${guildId}:${userId}`;
            if (!avatars) {
                if (!guildId) continue;
                const color = topRoleColor(roles, member.roles, guildId);
                if (color) rules.set(scoped, { id: "", userId, guildId, color: color as `#${string}` });
                else if (Array.isArray(member.roles)) rules.delete(scoped);
                continue;
            }
            if (guildId && typeof member.avatar === "string" && AVATAR_HASH.test(member.avatar)) {
                rules.set(scoped, { id: "", userId, guildId, avatar: member.avatar });
            } else if (guildId && mention?.member) {
                // The message's own member data is current, so a missing server avatar is real.
                rules.delete(scoped);
            }
            const hash = mention?.avatar ?? UserStore.getUser(userId)?.avatar ?? getCachedUser(userId)?.avatar;
            rules.set(userId, typeof hash === "string" && AVATAR_HASH.test(hash)
                ? { id: "", userId, avatar: hash }
                : { id: "", userId, avatar: null, defaultIndex: defaultAvatarIndex(userId) });
        }
        return null;
    });
    return () => {
        removeMessageAccessory(observer);
        rules.dispose();
        disposeRoles?.();
    };
}
