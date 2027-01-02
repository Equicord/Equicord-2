import { ChannelStore, RelationshipStore, SelectedChannelStore, UserStore } from "@api/Stores";

interface Typist {
    id: string;
    name: string;
    avatar?: string | null;
    memberAvatar?: string | null;
    roles: string[];
    timer: ReturnType<typeof setTimeout>;
}

/** Refresh the changed channel, or all rows when the session resets. */
export function trackTyping(refresh: (channelId?: string) => void) {
    const channels = new Map<string, Map<string, Typist>>();
    const guilds = new Map<string, string>();
    let account = UserStore.getCurrentUser()?.id;
    let current: string | undefined;

    function remove(channelId: string, userId?: string) {
        const users = channels.get(channelId);
        if (!users) return;
        if (userId) {
            const user = users.get(userId);
            if (!user) return;
            clearTimeout(user.timer);
            users.delete(userId);
        } else {
            for (const user of users.values()) clearTimeout(user.timer);
            users.clear();
        }
        if (!users.size) {
            channels.delete(channelId);
            guilds.delete(channelId);
        }
        refresh(channelId);
    }

    function clear() {
        for (const users of channels.values()) {
            for (const user of users.values()) clearTimeout(user.timer);
        }
        channels.clear();
        guilds.clear();
        account = UserStore.getCurrentUser()?.id;
        current = undefined;
        refresh();
    }

    function select({ channelId }: { channelId: string; }) {
        if (!channelId || channelId === current) return;
        const previous = current;
        current = channelId;
        if (previous && channels.has(previous)) refresh(previous);
        refresh(channelId);
    }

    function relationship({ id, user }: Record<string, any>) {
        const userId = id ?? user?.id;
        for (const [channelId, users] of channels) {
            if (!userId || users.has(userId)) refresh(channelId);
        }
    }

    function hydrate(channelId: string) {
        if (!channels.has(channelId)) return;
        const guild = ChannelStore.getChannel(channelId)?.guild_id;
        if (guild) guilds.set(channelId, guild);
        refresh(channelId);
    }

    return {
        channels, clear,
        get current() { return current ?? SelectedChannelStore.getChannelId(); },
        gateway: {
            READY: clear,
            USER_UPDATE({ id }: Record<string, any>) {
                if (id && id !== account) clear();
            },
            "equicord:channel-select": select,
            "equicord:channel-mounted": select,
            "equicord:channel-unmounted"({ channelId }: { channelId: string; }) {
                if (current !== undefined && current !== channelId) return;
                current = "";
                refresh(channelId);
            },
            "equicord:channel-hydrated"({ channelId }: { channelId: string; }) {
                hydrate(channelId);
            },
            "equicord:guild-hydrated"({ guildId }: { guildId: string; }) {
                for (const id of channels.keys()) {
                    if (guilds.get(id) === guildId || (!guilds.has(id) && ChannelStore.getChannel(id)?.guild_id === guildId)) {
                        guilds.set(id, guildId);
                        refresh(id);
                    }
                }
            },
            TYPING_START({ channel_id, guild_id, user_id, member }: Record<string, any>) {
                if (!channel_id || !user_id) return;
                // A typing event can precede the channel's cache hydration.
                const previousGuild = guilds.get(channel_id);
                const guildId = guild_id ?? previousGuild ?? ChannelStore.getChannel(channel_id)?.guild_id;
                if (guildId) guilds.set(channel_id, guildId);
                const user = member?.user ?? UserStore.getUser(user_id);
                const users = channels.get(channel_id) ?? new Map<string, Typist>();
                const prior = users.get(user_id);
                if (prior) clearTimeout(prior.timer);
                const timer = setTimeout(() => {
                    if (channels.get(channel_id)?.get(user_id)?.timer === timer) remove(channel_id, user_id);
                }, 10000);
                const next: Typist = {
                    id: user_id,
                    name: member?.nick || RelationshipStore.getRelationship(user_id)?.nickname || user?.global_name || user?.username || prior?.name || "Someone",
                    avatar: user?.avatar === undefined ? prior?.avatar : user.avatar,
                    memberAvatar: member?.avatar === undefined ? prior?.memberAvatar : member.avatar,
                    roles: Array.isArray(member?.roles) ? member.roles : prior?.roles ?? [],
                    timer,
                };
                users.set(user_id, next);
                channels.set(channel_id, users);
                // A repeat renews the expiry without repainting the same row.
                if (!prior || previousGuild !== guildId || prior.name !== next.name
                    || prior.avatar !== next.avatar || prior.memberAvatar !== next.memberAvatar
                    || prior.roles.length !== next.roles.length || prior.roles.some((role, index) => role !== next.roles[index])) {
                    refresh(channel_id);
                }
            },
            MESSAGE_CREATE({ channel_id, author }: Record<string, any>) {
                if (author?.id) remove(channel_id, author.id);
            },
            CHANNEL_DELETE({ id }: Record<string, any>) { remove(id); },
            THREAD_DELETE({ id }: Record<string, any>) { remove(id); },
            GUILD_DELETE({ id }: Record<string, any>) {
                for (const [channelId, guildId] of guilds) {
                    if (guildId === id) remove(channelId);
                }
            },
            RELATIONSHIP_ADD: relationship,
            RELATIONSHIP_UPDATE: relationship,
            RELATIONSHIP_REMOVE: relationship,
            USER_GUILD_SETTINGS_UPDATE({ guild_id }: Record<string, any>) {
                for (const channelId of channels.keys()) {
                    if (!guild_id || guilds.get(channelId) === guild_id) refresh(channelId);
                }
            },
        },
    };
}
