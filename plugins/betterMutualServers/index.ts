const { definePlugin, ui, stores, messages, native } = equicord;

let removeSection: (() => void) | null = null;

function getMutualServerLines(userId: string): string[] {
    const lines: string[] = [];
    for (const guild of stores.guilds()) {
        const members: any[] = Array.isArray(guild?.members) ? guild.members : [];
        const m = members.find(x => String(x?.user?.id ?? x?.user_id ?? "") === userId);
        if (!m) continue;
        const roleIds: string[] = Array.isArray(m.roles) ? m.roles.map(String) : [];
        const rolesMap = new Map<string, string>();
        for (const r of Array.isArray(guild.roles) ? guild.roles : []) {
            if (r?.id) rolesMap.set(String(r.id), String(r.name ?? r.id));
        }
        const roleNames = roleIds.map(id => rolesMap.get(id) ?? id).slice(0, 5);
        const roleLabel = roleIds.length
            ? `${roleIds.length} role${roleIds.length === 1 ? "" : "s"}: ${roleNames.join(", ")}${roleIds.length > 5 ? ", ..." : ""}`
            : "0 roles";
        const joined = m.joined_at ? ` | joined ${String(m.joined_at).slice(0, 10)}` : "";
        lines.push(`• ${guild.name || guild.id} (${roleLabel}${joined})`);
    }
    return lines;
}

definePlugin({
    name: "BetterMutualServers",
    description: "Shows roles and join dates in the Mutual Servers list.",
    tags: ["Roles", "Servers"],
    authors: [{ name: "Z1xus", id: "377450600797044746" }],

    start() {
        removeSection = ui.profileSections.add("better-mutual-servers", {
            label: "Mutual Servers (Roles & Join Dates)",
            onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                if (!userId) {
                    native.showToast?.("No user selected to inspect mutual servers.", "warning");
                    return;
                }
                const user = stores.user(userId);
                const displayName = user?.global_name || user?.username || userId;
                const lines = getMutualServerLines(userId);
                if (!lines.length) {
                    native.showToast?.(`No cached mutual servers found for ${displayName}.`, "info");
                    return;
                }
                ui.modals.alert(
                    `Mutual Servers — ${displayName} (${lines.length})`,
                    lines.join("\n"),
                );
            },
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
                const lines = getMutualServerLines(userId);
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length ? `Mutual servers for ${userId}:\n${lines.join("\n")}` : `No cached mutual servers found for ${userId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
