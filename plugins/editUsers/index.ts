const { definePlugin, dataStore, ui, messages } = equicord;

const STORE_KEY = "EditUsers_overrides";

interface UserOverride {
    username?: string;
    usernameColor?: string;
    avatarUrl?: string;
    pronouns?: string;
}

let overrides: Record<string, UserOverride> = {};
let removeMenu: (() => void) | null = null;

function applyToAuthor(author: Record<string, any> | undefined): boolean {
    if (!author || typeof author.id !== "string") return false;
    const ov = overrides[author.id];
    if (!ov) return false;
    let changed = false;
    if (ov.username) {
        author.global_name = ov.username;
        author.username = ov.username;
        changed = true;
    }
    return changed;
}

definePlugin({
    name: "EditUsers",
    description: "Customize how users appear in your Discord client.",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "V", id: "343383572805058560" }],

    async start() {
        const saved = await dataStore.get<Record<string, UserOverride>>(STORE_KEY);
        if (saved && typeof saved === "object") overrides = { ...saved };
        removeMenu = ui.contextMenus.add("user-context", {
            id: "vc-edit-user",
            label: "Edit User",
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            let changed = applyToAuthor(data.author);
            if (data.author?.id && overrides[data.author.id]?.username && data.member && typeof data.member === "object") {
                data.member.nick = overrides[data.author.id].username;
                changed = true;
            }
            if (changed) return data;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (data && applyToAuthor(data.author)) return data;
        },
    },

    commands: [
        {
            name: "edituser",
            description: "Set or clear a local display name override for a user",
            usage: "/edituser <userId> <newName|clear>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                const rest = ctx.args.slice(1).join(" ").trim();
                if (!userId || !rest) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /edituser <userId> <newName|clear>");
                    return { cancel: true };
                }
                if (rest.toLowerCase() === "clear") {
                    delete overrides[userId];
                    void dataStore.set(STORE_KEY, overrides);
                    messages.sendBotMessage(ctx.channelId, `EditUsers: cleared override for ${userId}.`);
                    return { cancel: true };
                }
                overrides[userId] = { ...(overrides[userId] ?? {}), username: rest };
                void dataStore.set(STORE_KEY, overrides);
                messages.sendBotMessage(ctx.channelId, `EditUsers: locally renamed ${userId} to "${rest}".`);
                return { cancel: true };
            },
        },
    ],
});
