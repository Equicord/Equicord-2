const { definePlugin, stores, messages, native } = equicord;

function resolveAvatarUrl(userId: string): string {
    const user = stores.user(userId);
    if (user?.avatar) {
        const ext = String(user.avatar).startsWith("a_") ? "gif" : "png";
        return `https://cdn.discordapp.com/avatars/${userId}/${user.avatar}.${ext}?size=256`;
    }
    return `https://cdn.discordapp.com/embed/avatars/0.png`;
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
            usage: "/petpet [userId|imageUrl]",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                let imageUrl = "";
                if (raw.startsWith("http://") || raw.startsWith("https://")) {
                    imageUrl = raw;
                } else {
                    const userId = raw.replace(/\D/g, "") || stores.me()?.id || "";
                    if (!userId) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /petpet <userId|imageUrl>");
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
