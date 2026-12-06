const { definePlugin } = equicord;

const LIKELY_SPAMMER_FLAG = 1 << 20;

function clearSpammerFlag(user: any): boolean {
    if (!user || typeof user !== "object") return false;
    let changed = false;
    if (typeof user.flags === "number" && (user.flags & LIKELY_SPAMMER_FLAG) !== 0) {
        user.flags &= ~LIKELY_SPAMMER_FLAG;
        changed = true;
    }
    if (typeof user.public_flags === "number" && (user.public_flags & LIKELY_SPAMMER_FLAG) !== 0) {
        user.public_flags &= ~LIKELY_SPAMMER_FLAG;
        changed = true;
    }
    return changed;
}

function scrubMessage(msg: any): boolean {
    if (!msg || typeof msg !== "object") return false;
    let changed = clearSpammerFlag(msg.author);
    if (msg.referenced_message) {
        if (clearSpammerFlag(msg.referenced_message.author)) changed = true;
    }
    if (Array.isArray(msg.mentions)) {
        for (const u of msg.mentions) {
            if (clearSpammerFlag(u)) changed = true;
        }
    }
    return changed;
}

definePlugin({
    name: "ILoveSpam",
    description: "Do not hide messages from 'likely spammers'",
    authors: [
        { name: "botato", id: "440990343899643943" },
        { name: "nyako", id: "118437263754395652" },
    ],
    tags: ["Utility", "Chat"],

    gatewayBefore: {
        MESSAGE_CREATE(data: any) {
            if (scrubMessage(data)) return data;
        },
        MESSAGE_UPDATE(data: any) {
            if (scrubMessage(data)) return data;
        },
        GUILD_MEMBER_ADD(data: any) {
            if (clearSpammerFlag(data?.user)) return data;
        },
        GUILD_MEMBER_UPDATE(data: any) {
            if (clearSpammerFlag(data?.user)) return data;
        },
        GUILD_CREATE(data: any) {
            let changed = false;
            if (Array.isArray(data?.members)) {
                for (const m of data.members) {
                    if (clearSpammerFlag(m?.user)) changed = true;
                }
            }
            if (changed) return data;
        },
        READY(data: any) {
            let changed = false;
            if (Array.isArray(data?.users)) {
                for (const u of data.users) {
                    if (clearSpammerFlag(u)) changed = true;
                }
            }
            if (changed) return data;
        },
    },
});
