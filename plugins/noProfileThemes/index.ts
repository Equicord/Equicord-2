const { definePlugin } = equicord;

let selfId: string | null = null;

function stripUserTheme(u: Record<string, any>): boolean {
    if (!u || typeof u !== "object" || (selfId && u.id === selfId)) return false;
    let changed = false;
    if (u.theme_colors !== undefined && u.theme_colors !== null) {
        delete u.theme_colors;
        changed = true;
    }
    if (u.profile_effect !== undefined && u.profile_effect !== null) {
        delete u.profile_effect;
        changed = true;
    }
    if (u.banner_color !== undefined && u.banner_color !== null) {
        delete u.banner_color;
        changed = true;
    }
    return changed;
}

definePlugin({
    name: "NoProfileThemes",
    description: "Completely removes Nitro profile themes from everyone but yourself",
    authors: [{ name: "TheKodeToad", id: "706152404072267788" }],
    tags: ["Appearance"],

    stop() {
        selfId = null;
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (!Array.isArray(data?.users)) return;
            let changed = false;
            for (const u of data.users) {
                if (stripUserTheme(u)) changed = true;
            }
            if (changed) return data;
        },
        USER_UPDATE(u: Record<string, any>) {
            if (stripUserTheme(u)) return u;
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (msg?.author && stripUserTheme(msg.author)) return msg;
        },
    },
});
