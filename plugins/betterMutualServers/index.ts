const { definePlugin, ui, stores, messages } = equicord;

let removeSection: (() => void) | null = null;

definePlugin({
    name: "BetterMutualServers",
    description: "Shows roles and join dates in the Mutual Servers list.",
    tags: ["Roles", "Servers"],
    authors: [{ name: "Z1xus", id: "377450600797044746" }],

    start() {
        removeSection = ui.profileSections.add("better-mutual-servers", {
            label: "Mutual Servers (Roles & Join Dates)",
        });
    },

    stop() {
        removeSection?.();
        removeSection = null;
    },

    commands: [
        {
            name: "mutuals",
            description: "List cached mutual servers (and join date / role count) for a user",
            usage: "/mutuals <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /mutuals <userId>");
                    return { cancel: true };
                }
                const lines: string[] = [];
                for (const guild of stores.guilds()) {
                    const members: any[] = Array.isArray(guild?.members) ? guild.members : [];
                    const m = members.find(x => String(x?.user?.id ?? x?.user_id ?? "") === userId);
                    if (!m) continue;
                    const roleCount = Array.isArray(m.roles) ? m.roles.length : 0;
                    const joined = m.joined_at ? ` joined ${String(m.joined_at).slice(0, 10)}` : "";
                    lines.push(`• ${guild.name || guild.id} (${roleCount} roles${joined})`);
                }
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length ? `Mutual servers for ${userId}:\n${lines.join("\n")}` : `No cached mutual servers found for ${userId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
