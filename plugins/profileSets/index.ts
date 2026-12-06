const { OptionType, definePlugin, definePluginSettings, dataStore, stores, messages, RestAPI } = equicord;

const STORE_KEY = "ProfileSets_presets";

interface ProfilePreset {
    name: string;
    global_name?: string;
    pronouns?: string;
    bio?: string;
}

let presets: ProfilePreset[] = [];

const settings = definePluginSettings({
    avatarSize: {
        type: OptionType.SLIDER,
        description: "Avatar size in preset list.",
        markers: [56, 64, 72, 80, 88, 96],
        default: 56,
    },
});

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
    },

    commands: [
        {
            name: "profileset",
            description: "Save, apply, list, or delete Discord profile presets (bio/display name/pronouns)",
            usage: "/profileset <save|apply|list|delete> [name] [bio]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const name = (ctx.args[1] || "").trim();
                const bio = ctx.args.slice(2).join(" ").trim();
                if (sub === "save" && name) {
                    const me = stores.me();
                    const entry: ProfilePreset = {
                        name,
                        global_name: typeof me?.global_name === "string" ? me.global_name : undefined,
                        bio: bio || (typeof me?.bio === "string" ? me.bio : ""),
                    };
                    presets = [...presets.filter(p => p.name.toLowerCase() !== name.toLowerCase()), entry];
                    void dataStore.set(STORE_KEY, presets);
                    messages.sendBotMessage(ctx.channelId, `Saved profile preset "${name}" (${presets.length} total).`);
                } else if (sub === "apply" && name) {
                    const preset = presets.find(p => p.name.toLowerCase() === name.toLowerCase());
                    if (!preset) {
                        messages.sendBotMessage(ctx.channelId, `Profile preset "${name}" not found.`);
                        return { cancel: true };
                    }
                    const body: Record<string, any> = {};
                    if (preset.bio !== undefined) body.bio = preset.bio;
                    if (preset.global_name !== undefined) body.global_name = preset.global_name;
                    void RestAPI.patch({ url: "/users/@me/profile", body })
                        .then(() => messages.sendBotMessage(ctx.channelId, `Applied profile preset "${preset.name}".`))
                        .catch(() => messages.sendBotMessage(ctx.channelId, `Failed to apply profile preset "${preset.name}".`));
                } else if (sub === "delete" && name) {
                    presets = presets.filter(p => p.name.toLowerCase() !== name.toLowerCase());
                    void dataStore.set(STORE_KEY, presets);
                    messages.sendBotMessage(ctx.channelId, `Deleted profile preset "${name}".`);
                } else {
                    const lines = presets.map(p => `• ${p.name}${p.bio ? ` — ${p.bio.slice(0, 50)}` : ""}`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? `Profile presets:\n${lines.join("\n")}` : "No profile presets saved.");
                }
                return { cancel: true };
            },
        },
    ],
});
