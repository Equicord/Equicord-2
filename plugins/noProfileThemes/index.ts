const { definePlugin, stores } = equicord;

let selfId: string | null = null;

function currentSelfId(): string | null {
    if (selfId) return selfId;
    const id = stores.me()?.id;
    return typeof id === "string" ? id : null;
}

function stripUserTheme(u: Record<string, any> | undefined): boolean {
    if (!u || typeof u !== "object") return false;
    const me = currentSelfId();
    if (me && u.id === me) return false;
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
    if (u.user_profile && typeof u.user_profile === "object") {
        if (u.user_profile.theme_colors !== undefined && u.user_profile.theme_colors !== null) {
            delete u.user_profile.theme_colors;
            changed = true;
        }
        if (u.user_profile.profile_effect !== undefined && u.user_profile.profile_effect !== null) {
            delete u.user_profile.profile_effect;
            changed = true;
        }
    }
    return changed;
}

function stripMemberTheme(m: Record<string, any> | undefined): boolean {
    if (!m || typeof m !== "object") return false;
    const me = currentSelfId();
    const uid = m.user?.id ?? m.user_id;
    if (me && uid === me) return false;
    let changed = stripUserTheme(m.user);
    if (m.user_profile && typeof m.user_profile === "object") {
        if (m.user_profile.theme_colors !== undefined && m.user_profile.theme_colors !== null) {
            delete m.user_profile.theme_colors;
            changed = true;
        }
        if (m.user_profile.profile_effect !== undefined && m.user_profile.profile_effect !== null) {
            delete m.user_profile.profile_effect;
            changed = true;
        }
    }
    return changed;
}

function stripMessageThemes(msg: Record<string, any> | undefined): boolean {
    if (!msg || typeof msg !== "object") return false;
    let changed = false;
    if (stripUserTheme(msg.author)) changed = true;
    if (Array.isArray(msg.mentions)) {
        for (const u of msg.mentions) {
            if (stripUserTheme(u)) changed = true;
        }
    }
    if (msg.referenced_message && stripUserTheme(msg.referenced_message.author)) {
        changed = true;
    }
    return changed;
}

definePlugin({
    name: "NoProfileThemes",
    description: "Completely removes Nitro profile themes from everyone but yourself",
    authors: [{ name: "TheKodeToad", id: "706152404072267788" }],
    tags: ["Appearance"],

    start() {
        const id = stores.me()?.id;
        selfId = typeof id === "string" ? id : null;
    },

    stop() {
        selfId = null;
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            let changed = false;
            if (Array.isArray(data?.users)) {
                for (const u of data.users) {
                    if (stripUserTheme(u)) changed = true;
                }
            }
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) {
                    if (Array.isArray(ch?.recipients)) {
                        for (const r of ch.recipients) {
                            if (stripUserTheme(r)) changed = true;
                        }
                    }
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.members)) {
                        for (const m of g.members) {
                            if (stripMemberTheme(m)) changed = true;
                        }
                    }
                }
            }
            if (changed) return data;
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (!Array.isArray(g?.members)) return;
            let changed = false;
            for (const m of g.members) {
                if (stripMemberTheme(m)) changed = true;
            }
            if (changed) return g;
        },
        GUILD_MEMBERS_CHUNK(chunk: Record<string, any>) {
            if (!Array.isArray(chunk?.members)) return;
            let changed = false;
            for (const m of chunk.members) {
                if (stripMemberTheme(m)) changed = true;
            }
            if (changed) return chunk;
        },
        GUILD_MEMBER_ADD(m: Record<string, any>) {
            if (stripMemberTheme(m)) return m;
        },
        GUILD_MEMBER_UPDATE(m: Record<string, any>) {
            if (stripMemberTheme(m)) return m;
        },
        USER_UPDATE(u: Record<string, any>) {
            if (stripUserTheme(u)) return u;
        },
        PRESENCE_UPDATE(p: Record<string, any>) {
            if (stripUserTheme(p?.user)) return p;
        },
        RELATIONSHIP_ADD(r: Record<string, any>) {
            if (stripUserTheme(r?.user)) return r;
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (stripMessageThemes(msg)) return msg;
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (stripMessageThemes(msg)) return msg;
        },
    },
});
