const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    dontShowForBots: {
        description: "Don't show extra tags for bots (excluding webhooks)",
        type: OptionType.BOOLEAN,
        default: false,
    },
    dontShowBotTag: {
        description: "Only show extra tags for bots / Hide [APP] text",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
    showWebhookTagFully: {
        description: "Show Webhook tag in followed channels like announcements",
        type: OptionType.BOOLEAN,
        default: false,
    },
    noAppsAllowed: {
        description: "Replaces app for bot",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
    tagSettings: {
        type: OptionType.COMPONENT,
        description: "Configure tag labels and visibility",
        render(): Equicord.UiNode {
            return {
                type: "text",
                text: "Tags computed from guild roles & permissions: OWNER, ADMIN, STAFF, MOD, VC MOD, WEBHOOK.",
                color: "muted",
            };
        },
    },
});

const ADMIN = 1n << 3n;
const MANAGE_GUILD = 1n << 5n;
const MANAGE_MESSAGES = 1n << 13n;
const KICK_MEMBERS = 1n << 1n;
const BAN_MEMBERS = 1n << 2n;
const MOVE_MEMBERS = 1n << 24n;

function computeTags(guildId: string | undefined, userId: string): string[] {
    const out: string[] = [];
    const user = stores.user(userId);
    if (user?.bot) {
        if (!settings.store.dontShowBotTag) out.push(settings.store.noAppsAllowed ? "BOT" : "APP");
        if (settings.store.dontShowForBots) return out;
    }
    if (!guildId) return out;
    const guild = stores.guild(guildId);
    if (!guild) return out;
    if (String(guild.owner_id ?? "") === userId) {
        out.push("OWNER");
        return out;
    }
    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === userId);
    const roleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
    const roles: any[] = Array.isArray(guild.roles) ? guild.roles : [];
    let perms = 0n;
    for (const r of roles) {
        if (roleIds.has(String(r?.id)) || String(r?.id) === guildId) {
            try { perms |= BigInt(r?.permissions ?? "0"); } catch { /* ignore */ }
        }
    }
    if ((perms & ADMIN) === ADMIN) out.push("ADMIN");
    else if ((perms & MANAGE_GUILD) === MANAGE_GUILD) out.push("STAFF");
    else if ((perms & (KICK_MEMBERS | BAN_MEMBERS | MANAGE_MESSAGES)) !== 0n) out.push("MOD");
    else if ((perms & MOVE_MEMBERS) === MOVE_MEMBERS) out.push("VC MOD");
    return out;
}

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "MoreUserTags",
    description: "Adds tags for webhooks and moderative roles (owner, admin, etc.)",
    tags: ["Appearance", "Chat"],
    authors: [
        { name: "Cynosphere", id: "150745989836308480" },
        { name: "sunnie", id: "406028027768733696" },
        { name: "RyanCaoDev", id: "952235800110694471" },
        { name: "LordElias", id: "319460781567639554" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "Hen", id: "279266228151779329" },
        { name: "meowabyte", id: "105170831130234880" },
    ],
    settings,

    start() {
        removeDeco = ui.messageDecorations.add("more-user-tags", {
            label: "User Role Tags",
            onClick(event) {
                const msg = event.channelId && event.messageId
                    ? stores.message(event.channelId, event.messageId)
                    : undefined;
                const userId = event.userId || (msg?.author?.id ? String(msg.author.id) : "") || String(stores.me()?.id ?? "");
                const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
                if (!userId) {
                    native.showToast?.("MoreUserTags: no user available in context.", "warning");
                    return;
                }
                const tags = computeTags(guildId, userId);
                if (msg?.webhook_id && !tags.includes("WEBHOOK")) {
                    tags.push("WEBHOOK");
                }
                const user = stores.user(userId) ?? msg?.author;
                const name = String(user?.global_name || user?.username || userId);
                const guildName = guildId ? (stores.guild(guildId)?.name || guildId) : "Direct Message";
                const summary = tags.length ? `[${tags.join("] [")}]` : "No special moderation/staff tags";
                ui.modals.alert("User Role Tags", `User: ${name} (${userId})\nServer: ${guildName}\nTags: ${summary}`);
            },
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },

    commands: [
        {
            name: "usertags",
            description: "Inspect computed moderation/staff tags for a user in this server",
            usage: "/usertags [userId] [guildId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const guildId = ctx.args[1] || stores.channel(ctx.channelId)?.guild_id;
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /usertags <userId> [guildId]");
                    return { cancel: true };
                }
                const tags = computeTags(guildId, userId);
                messages.sendBotMessage(
                    ctx.channelId,
                    tags.length ? `Tags for ${userId}: [${tags.join("] [")}]` : `No special tags for ${userId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
