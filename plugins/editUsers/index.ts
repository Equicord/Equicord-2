const { definePlugin, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "EditUsers_overrides";

const enum OverrideFlags {
    None = 0,
    PreferServerNicks = 1 << 0,
    DisableNicks = 1 << 1,
    KeepServerAvatar = 1 << 2,
    DisableServerAvatars = 1 << 3,
    KeepServerBanner = 1 << 4,
    DisableServerBanners = 1 << 5,
    OverrideRoleColor = 1 << 6,
    UseDefaultAvatar = 1 << 7,
}

type UserTag = "" | "BOT" | "OFFICIAL" | "SERVER" | "ORIGINAL_POSTER" | "NONE";

interface UserOverride {
    username?: string;
    usernameColor?: string;
    avatarUrl?: string;
    bannerUrl?: string;
    bannerColor?: string;
    pronouns?: string;
    tag?: UserTag;
    flags?: OverrideFlags;
}

let overrides: Record<string, UserOverride> = {};
const cleanups: (() => void)[] = [];

function hasFlag(flags: OverrideFlags | undefined, flag: OverrideFlags): boolean {
    return Boolean((flags ?? 0) & flag);
}

function getEffectiveName(userId: string | undefined, nickname?: string | null): string | undefined {
    if (!userId) return nickname ?? undefined;
    const ov = overrides[userId];
    if (!ov) return nickname ?? undefined;
    if (hasFlag(ov.flags, OverrideFlags.DisableNicks)) {
        return ov.username || undefined;
    }
    if (hasFlag(ov.flags, OverrideFlags.PreferServerNicks) && nickname) {
        return nickname;
    }
    return ov.username || nickname || undefined;
}

function applyToUserObject(user: Record<string, any> | undefined): boolean {
    if (!user || typeof user.id !== "string") return false;
    const ov = overrides[user.id];
    if (!ov) return false;
    let changed = false;
    if (ov.username) {
        user.global_name = ov.username;
        user.username = ov.username;
        changed = true;
    }
    if (hasFlag(ov.flags, OverrideFlags.UseDefaultAvatar) && user.avatar !== null) {
        user.avatar = null;
        changed = true;
    }
    if (ov.tag === "NONE" && user.bot) {
        user.bot = false;
        changed = true;
    } else if ((ov.tag === "BOT" || ov.tag === "OFFICIAL") && !user.bot) {
        user.bot = true;
        changed = true;
    }
    return changed;
}

function applyToMember(userId: string | undefined, member: Record<string, any> | undefined): boolean {
    if (!userId || !member || typeof member !== "object") return false;
    const ov = overrides[userId];
    if (!ov) return false;
    let changed = false;
    const nextNick = getEffectiveName(userId, member.nick);
    if (hasFlag(ov.flags, OverrideFlags.DisableNicks)) {
        const target = ov.username ?? null;
        if (member.nick !== target) {
            member.nick = target;
            changed = true;
        }
    } else if (nextNick && nextNick !== member.nick && (!hasFlag(ov.flags, OverrideFlags.PreferServerNicks) || !member.nick)) {
        member.nick = nextNick;
        changed = true;
    }
    if (hasFlag(ov.flags, OverrideFlags.DisableServerAvatars) && member.avatar) {
        member.avatar = null;
        changed = true;
    }
    return changed;
}

function applyToMessage(data: Record<string, any>): boolean {
    if (!data || typeof data !== "object") return false;
    let changed = applyToUserObject(data.author);
    if (applyToMember(data.author?.id, data.member)) changed = true;
    if (data.referenced_message && typeof data.referenced_message === "object") {
        if (applyToUserObject(data.referenced_message.author)) changed = true;
        if (applyToMember(data.referenced_message.author?.id, data.referenced_message.member)) changed = true;
    }
    if (Array.isArray(data.mentions)) {
        for (const mention of data.mentions) {
            if (applyToUserObject(mention)) changed = true;
            if (applyToMember(mention?.id, mention?.member)) changed = true;
        }
    }
    return changed;
}

function saveOverrides(): void {
    void dataStore.set(STORE_KEY, overrides);
}

function handleEditUserClick(event: Equicord.UiClickEvent): void {
    const userId = event.userId || "";
    if (!userId) {
        const entries = Object.entries(overrides);
        ui.modals.alert(
            "Edit Users",
            entries.length
                ? entries.slice(0, 15).map(([id, ov]) => `• ${id} → "${ov.username || "(custom)"}"${ov.pronouns ? ` (${ov.pronouns})` : ""}`).join("\n")
                : "No local user overrides set. Use /edituser <userId> <newName|clear>.",
        );
        return;
    }

    const user = stores.user(userId);
    const realName = user?.global_name || user?.username || userId;
    const current = overrides[userId];
    const clip = (native.readClipboard?.() ?? "").trim();
    const hasClipboardName = clip.length > 0 && clip.length <= 32 && !/[\r\n]/.test(clip);

    if (hasClipboardName && clip !== current?.username) {
        ui.modals.confirm({
            title: `Edit User — ${realName}`,
            body: `Locally rename ${realName} (${userId}) to "${clip}"?${current?.username ? `\nCurrent override: "${current.username}"` : ""}`,
            confirmText: "Apply Name",
            onConfirm() {
                overrides[userId] = { ...(overrides[userId] ?? {}), username: clip };
                saveOverrides();
                native.showToast?.(`EditUsers: locally renamed ${realName} to "${clip}".`, "success");
            },
        });
        return;
    }

    if (current && Object.values(current).some(Boolean)) {
        const details = [
            current.username ? `Name: "${current.username}"` : null,
            current.pronouns ? `Pronouns: ${current.pronouns}` : null,
            current.usernameColor ? `Color: #${current.usernameColor}` : null,
            current.tag ? `Tag: ${current.tag}` : null,
        ].filter(Boolean).join("\n");
        ui.modals.confirm({
            title: `Edit User — ${realName}`,
            body: `Current local override for ${realName}:\n${details}\n\nCopy a new display name (<=32 chars) to clipboard to change it, or confirm to clear.`,
            confirmText: "Clear Override",
            onConfirm() {
                delete overrides[userId];
                saveOverrides();
                native.showToast?.(`EditUsers: cleared local override for ${realName}.`, "info");
            },
        });
        return;
    }

    const cmd = `/edituser ${userId} `;
    native.copyToClipboard?.(cmd);
    native.showToast?.("Copied /edituser command template to clipboard.", "info");
    ui.modals.alert(
        `Edit User — ${realName}`,
        `No local override is set for ${realName} (${userId}).\nCopy a display name (<=32 chars) to your clipboard and click "Edit User" again, or paste "${cmd}<newName>" in chat.`,
    );
}

definePlugin({
    name: "EditUsers",
    description: "Customize how users appear in your Discord client.",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "V", id: "343383572805058560" }],

    async start() {
        const saved = await dataStore.get<Record<string, UserOverride>>(STORE_KEY);
        if (saved && typeof saved === "object") overrides = { ...saved };

        const menuItem = {
            icon: "icons/Pencil.svg",
            id: "vc-edit-user",
            label: "Edit User",
            onClick: handleEditUserClick,
        };
        cleanups.push(
            ui.contextMenus.add("user-context", menuItem),
            ui.contextMenus.add("user-profile-overflow-menu", menuItem),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        overrides = {};
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (applyToMessage(data)) return data;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (applyToMessage(data)) return data;
        },
        GUILD_MEMBER_UPDATE(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            let changed = applyToUserObject(data.user);
            if (applyToMember(data.user?.id, data)) changed = true;
            if (changed) return data;
        },
        GUILD_MEMBER_ADD(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            let changed = applyToUserObject(data.user);
            if (applyToMember(data.user?.id, data)) changed = true;
            if (changed) return data;
        },
        USER_UPDATE(data: Record<string, any>) {
            if (applyToUserObject(data)) return data;
        },
    },

    commands: [
        {
            name: "edituser",
            description: "Set, list, or clear local display overrides for a user",
            usage: "/edituser <userId> <newName|clear> | /edituser list",
            execute(ctx) {
                if ((ctx.args[0] || "").toLowerCase() === "list") {
                    const entries = Object.entries(overrides);
                    messages.sendBotMessage(
                        ctx.channelId,
                        entries.length
                            ? entries.map(([id, ov]) => `${id} -> "${ov.username || "(custom)"}"${ov.pronouns ? ` (${ov.pronouns})` : ""}`).join("\n")
                            : "EditUsers: no local user overrides set.",
                    );
                    return { cancel: true };
                }

                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                const rest = ctx.args.slice(1).join(" ").trim();
                if (!userId || !rest) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /edituser <userId> <newName|clear>");
                    return { cancel: true };
                }
                if (rest.toLowerCase() === "clear") {
                    delete overrides[userId];
                    saveOverrides();
                    messages.sendBotMessage(ctx.channelId, `EditUsers: cleared override for ${userId}.`);
                    return { cancel: true };
                }
                if (rest.length > 32 || /[\r\n]/.test(rest)) {
                    return { reply: "Enter a single-line name of up to 32 characters." };
                }
                overrides[userId] = { ...(overrides[userId] ?? {}), username: rest };
                saveOverrides();
                messages.sendBotMessage(ctx.channelId, `EditUsers: locally renamed ${userId} to "${rest}".`);
                return { cancel: true };
            },
        },
    ],
});
