const { definePlugin, stores, users, messages, native } = equicord;

function defaultAvatarIndex(userId: string, discriminator?: string | null): number {
    if (discriminator && discriminator !== "0" && /^\d+$/.test(discriminator)) {
        return Number(discriminator) % 5;
    }
    if (/^\d+$/.test(userId)) {
        return Number((BigInt(userId) >> 22n) % 6n);
    }
    return 0;
}

function resolveAvatarUrl(userId: string): string {
    const user = stores.user(userId) ?? users.get(userId);
    if (user?.avatar) {
        return `https://cdn.discordapp.com/avatars/${userId}/${user.avatar}.png?size=256`;
    }
    const index = defaultAvatarIndex(userId, (user as Record<string, any> | undefined)?.discriminator);
    return `https://cdn.discordapp.com/embed/avatars/${index}.png`;
}

function findUserIdByName(channelId: string, query: string): string | undefined {
    const lower = query.toLowerCase();
    const guildId = stores.channel(channelId)?.guild_id;
    if (guildId) {
        const guild = stores.guild(guildId);
        if (Array.isArray(guild?.members)) {
            const match = guild.members.find((m: any) => {
                const u = m?.user;
                return String(m?.nick ?? "").toLowerCase() === lower
                    || String(u?.username ?? "").toLowerCase() === lower
                    || String(u?.global_name ?? "").toLowerCase() === lower;
            });
            if (match?.user?.id) return String(match.user.id);
        }
    }
    const friend = stores.friends().find(r => {
        const u = r?.user ?? (r?.id ? stores.user(String(r.id)) : undefined);
        return String(u?.username ?? "").toLowerCase() === lower
            || String(u?.global_name ?? "").toLowerCase() === lower;
    });
    return friend?.id ? String(friend.id) : undefined;
}

definePlugin({
    name: "PetPet",
    description: "Adds a /petpet slash command to create headpet gifs from any image",
    tags: ["Fun", "Commands"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "u32", id: "1063237286818488351" },
    ],

    commands: [
        {
            name: "petpet",
            description: "Generate a headpet gif URL for a user or image URL",
            usage: "/petpet [userId|@mention|username|imageUrl]",
            execute(ctx) {
                const raw = ctx.rawArgs.trim().replace(/^<(.+)>$/, "$1");
                let imageUrl = "";
                if (raw.startsWith("http://") || raw.startsWith("https://")) {
                    imageUrl = raw;
                } else if (!raw) {
                    const selfId = stores.me()?.id;
                    if (!selfId) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /petpet <userId|imageUrl>");
                        return { cancel: true };
                    }
                    imageUrl = resolveAvatarUrl(String(selfId));
                } else {
                    const mentionMatch = raw.match(/^@?!?(\d+)$/) ?? raw.match(/^(\d+)$/);
                    const userId = mentionMatch?.[1] ?? findUserIdByName(ctx.channelId, raw);
                    if (!userId) {
                        messages.sendBotMessage(ctx.channelId, `Could not resolve user or image URL from "${raw}". Usage: /petpet <userId|imageUrl>`);
                        return { cancel: true };
                    }
                    imageUrl = resolveAvatarUrl(userId);
                }
                const petUrl = `https://api.popcat.xyz/pet?image=${encodeURIComponent(imageUrl)}`;
                native.copyToClipboard?.(petUrl);
                return { content: petUrl };
            },
        },
    ],
});
