const { definePlugin } = equicord;

function rewriteActivities(activities: unknown): boolean {
    if (!Array.isArray(activities)) return false;
    let changed = false;
    for (const activity of activities) {
        if (
            activity &&
            typeof activity === "object" &&
            activity.type === 2 &&
            (activity.name === "Spotify" || activity.id === "spotify:1") &&
            typeof activity.details === "string" &&
            activity.details.length > 0 &&
            activity.state !== activity.details
        ) {
            activity.state = activity.details;
            changed = true;
        }
    }
    return changed;
}

definePlugin({
    name: "ShowSongName",
    description: "Shows song name instead of artist for Spotify activity",
    authors: [{ name: "prism", id: "390884143749136386" }],
    tags: ["Activity"],

    gatewayBefore: {
        PRESENCE_UPDATE(data: any) {
            if (rewriteActivities(data?.activities)) return data;
        },
        READY(data: any) {
            let changed = false;
            if (Array.isArray(data?.presences)) {
                for (const p of data.presences) {
                    if (rewriteActivities(p?.activities)) changed = true;
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.presences)) {
                        for (const p of g.presences) {
                            if (rewriteActivities(p?.activities)) changed = true;
                        }
                    }
                }
            }
            if (changed) return data;
        },
        GUILD_CREATE(data: any) {
            let changed = false;
            if (Array.isArray(data?.presences)) {
                for (const p of data.presences) {
                    if (rewriteActivities(p?.activities)) changed = true;
                }
            }
            if (changed) return data;
        },
    },
});
