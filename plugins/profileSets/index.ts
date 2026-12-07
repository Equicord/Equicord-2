const { OptionType, definePlugin, definePluginSettings, dataStore, stores, messages, RestAPI, files, ui, native } = equicord;

const STORE_KEY = "ProfileSets_presets";

interface ProfilePreset {
    name: string;
    timestamp: number;
    global_name?: string | null;
    pronouns?: string | null;
    bio?: string | null;
    accent_color?: number | null;
    theme_colors?: number[] | null;
    avatar_url?: string | null;
    banner_url?: string | null;
}

let presets: ProfilePreset[] = [];
let removeProfileSection: (() => void) | undefined;

const settings = definePluginSettings({
    avatarSize: {
        type: OptionType.SLIDER,
        description: "Avatar size in preset list.",
        markers: [56, 64, 72, 80, 88, 96],
        default: 56,
    },
});

function syncProfileSection(): void {
    const meta = {
        label: presets.length ? `Profile Sets (${presets.length})` : "Profile Sets",
        icon: "icons/UserSquare.svg",
        tooltip: "Manage saved profile presets via /profileset",
        color: "default" as const,
    };
    if (!removeProfileSection) {
        removeProfileSection = ui.profileSections.add("profile-sets", {
            ...meta,
            onClick: () => {
                const lines = presets.length
                    ? presets.map((p, idx) => `${idx + 1}. ${p.name}${p.bio ? ` — ${p.bio.slice(0, 60)}` : ""}`).join("\n")
                    : "No presets saved yet. Use /profileset save <name> [bio].";
                ui.modals.alert(`Profile Sets (${presets.length})`, lines);
            },
        });
    } else {
        ui.profileSections.update("profile-sets", meta);
    }
}

async function applyPreset(preset: ProfilePreset, guildId?: string): Promise<void> {
    if (guildId) {
        const guildBody: Record<string, any> = {};
        if (preset.bio !== undefined) guildBody.bio = preset.bio ?? "";
        if (preset.pronouns !== undefined) guildBody.pronouns = preset.pronouns ?? "";
        if (preset.global_name !== undefined) guildBody.nick = preset.global_name ?? null;
        await RestAPI.patch({ url: `/guilds/${guildId}/members/@me`, body: guildBody });
        return;
    }

    const profileBody: Record<string, any> = {};
    if (preset.bio !== undefined) profileBody.bio = preset.bio ?? "";
    if (preset.pronouns !== undefined) profileBody.pronouns = preset.pronouns ?? "";
    if (preset.accent_color !== undefined) profileBody.accent_color = preset.accent_color;
    if (preset.theme_colors !== undefined) profileBody.theme_colors = preset.theme_colors;
    if (Object.keys(profileBody).length > 0) {
        await RestAPI.patch({ url: "/users/@me/profile", body: profileBody });
    }

    const me = stores.me();
    if (preset.global_name !== undefined && preset.global_name !== (me?.global_name ?? null)) {
        await RestAPI.patch({ url: "/users/@me", body: { global_name: preset.global_name } });
    }
}

definePlugin({
    name: "ProfileSets",
    description: "Allows you to save and load different profile presets.",
    tags: ["Appearance", "Customisation", "Utility"],
    authors: [
        { name: "omaw", id: "1155026301791514655" },
        { name: "justjxke", id: "852558183087472640" },
    ],
    settings,

    async start() {
        const saved = await dataStore.get<ProfilePreset[]>(STORE_KEY);
        if (Array.isArray(saved)) presets = saved;
        syncProfileSection();
    },

    stop() {
        removeProfileSection?.();
        removeProfileSection = undefined;
    },

    commands: [
        {
            name: "profileset",
            description: "Save, apply, list, rename, delete, export, or import Discord profile presets",
            usage: "/profileset <save|apply|list|delete|rename|export|import> [name] [bio/newName]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const name = (ctx.args[1] || "").trim();
                const rest = ctx.args.slice(2).join(" ").trim();
                if (sub === "save" && name) {
                    const me = stores.me();
                    const entry: ProfilePreset = {
                        name,
                        timestamp: Date.now(),
                        global_name: typeof me?.global_name === "string" ? me.global_name : null,
                        pronouns: typeof me?.pronouns === "string" ? me.pronouns : undefined,
                        bio: rest || (typeof me?.bio === "string" ? me.bio : ""),
                        accent_color: typeof me?.accent_color === "number" ? me.accent_color : undefined,
                    };
                    presets = [...presets.filter(p => p.name.toLowerCase() !== name.toLowerCase()), entry];
                    void dataStore.set(STORE_KEY, presets);
                    syncProfileSection();
                    messages.sendBotMessage(ctx.channelId, `Saved profile preset "${name}" (${presets.length} total).`);
                } else if (sub === "apply" && name) {
                    const preset = presets.find(p => p.name.toLowerCase() === name.toLowerCase());
                    if (!preset) {
                        messages.sendBotMessage(ctx.channelId, `Profile preset "${name}" not found.`);
                        return { cancel: true };
                    }
                    const targetGuildId = rest && /^\d{17,20}$/.test(rest) ? rest : undefined;
                    void applyPreset(preset, targetGuildId)
                        .then(() => messages.sendBotMessage(ctx.channelId, `Applied profile preset "${preset.name}".`))
                        .catch(() => messages.sendBotMessage(ctx.channelId, `Failed to apply profile preset "${preset.name}".`));
                } else if (sub === "rename" && name && rest) {
                    const idx = presets.findIndex(p => p.name.toLowerCase() === name.toLowerCase());
                    if (idx === -1) {
                        messages.sendBotMessage(ctx.channelId, `Profile preset "${name}" not found.`);
                        return { cancel: true };
                    }
                    presets[idx] = { ...presets[idx], name: rest, timestamp: Date.now() };
                    void dataStore.set(STORE_KEY, presets);
                    syncProfileSection();
                    messages.sendBotMessage(ctx.channelId, `Renamed profile preset "${name}" to "${rest}".`);
                } else if (sub === "delete" && name) {
                    presets = presets.filter(p => p.name.toLowerCase() !== name.toLowerCase());
                    void dataStore.set(STORE_KEY, presets);
                    syncProfileSection();
                    messages.sendBotMessage(ctx.channelId, `Deleted profile preset "${name}".`);
                } else if (sub === "export") {
                    const filename = `profile-presets-main-${Date.now()}.json`;
                    void files.saveJson(filename, JSON.stringify(presets, null, 2))
                        .then(ok => native.showToast?.(ok ? `Exported ${presets.length} profile presets.` : "Export cancelled.", ok ? "success" : "info"))
                        .catch(() => native.showToast?.("Failed to export profile presets.", "danger"));
                } else if (sub === "import") {
                    void files.pickJson()
                        .then(raw => {
                            if (!raw) return;
                            const parsed = JSON.parse(raw);
                            if (!Array.isArray(parsed)) {
                                native.showToast?.("Failed to import presets. The file might be invalid.", "danger");
                                return;
                            }
                            const valid: ProfilePreset[] = parsed
                                .filter((p: any) => p && typeof p === "object" && typeof p.name === "string" && p.name.trim().length > 0)
                                .map((p: any) => ({
                                    ...p,
                                    name: p.name.trim(),
                                    timestamp: typeof p.timestamp === "number" && Number.isFinite(p.timestamp) ? p.timestamp : Date.now(),
                                }));
                            if (!valid.length) {
                                native.showToast?.("Failed to import presets. No valid entries found.", "danger");
                                return;
                            }
                            presets = [...presets, ...valid];
                            void dataStore.set(STORE_KEY, presets);
                            syncProfileSection();
                            native.showToast?.(`Imported ${valid.length} profile presets.`, "success");
                        })
                        .catch(() => native.showToast?.("Failed to import presets. The file might be invalid.", "danger"));
                } else {
                    const lines = presets.map(p => `• ${p.name}${p.bio ? ` — ${p.bio.slice(0, 50)}` : ""}`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? `Profile presets:\n${lines.join("\n")}` : "No profile presets saved.");
                }
                return { cancel: true };
            },
        },
    ],
});
