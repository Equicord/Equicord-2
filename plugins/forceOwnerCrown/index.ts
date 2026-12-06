const { definePlugin, ui, stores, messages } = equicord;

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "ForceOwnerCrown",
    description: "Force the owner crown next to usernames even if the server is large.",
    tags: ["Roles", "Appearance", "Servers"],
    authors: [
        { name: "D3SOX", id: "201052085641281538" },
        { name: "Nickyux", id: "427146305651998721" },
    ],

    start() {
        removeSlot = ui.memberList.add("force-owner-crown", { label: "Owner Crown" });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    commands: [
        {
            name: "owner",
            description: "Show the owner of the current (or specified) server",
            usage: "/owner [guildId]",
            execute(ctx) {
                const gid = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id || "";
                const guild = gid ? stores.guild(gid) : undefined;
                if (!guild?.owner_id) {
                    messages.sendBotMessage(ctx.channelId, "ForceOwnerCrown: server owner not cached.");
                    return { cancel: true };
                }
                const owner = stores.user(String(guild.owner_id));
                const label = owner?.global_name || owner?.username || String(guild.owner_id);
                messages.sendBotMessage(ctx.channelId, `👑 Owner of ${guild.name || gid}: ${label} (<@${guild.owner_id}>)`);
                return { cancel: true };
            },
        },
    ],
});
