const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native, RestAPI } = equicord;

const settings = definePluginSettings({
    nitroFirst: {
        description: "Default color source if both are present",
        type: OptionType.SELECT,
        options: [
            { label: "Nitro colors", value: true, default: true },
            { label: "Fake colors", value: false },
        ],
    },
});

// 3y3 invisible Unicode tag encoding used by Vencord/Equicord FakeProfileThemes
function encode3y3(primaryHex: string, accentHex: string): string {
    const raw = `[#${primaryHex.replace(/^#/, "")},#${accentHex.replace(/^#/, "")}]`;
    let out = "";
    for (const ch of raw) {
        const code = ch.codePointAt(0)!;
        if (code >= 0x20 && code <= 0x7f) {
            out += String.fromCodePoint(code + 0xe0000);
        }
    }
    return ` ${out}`;
}

function decode3y3(text: string): [string, string] | null {
    let decoded = "";
    for (const ch of text) {
        const cp = ch.codePointAt(0)!;
        if (cp >= 0xe0020 && cp <= 0xe007f) {
            decoded += String.fromCodePoint(cp - 0xe0000);
        }
    }
    const m = decoded.match(/\[#([0-9a-fA-F]{1,6}),#([0-9a-fA-F]{1,6})\]/);
    return m ? [`#${m[1].toLowerCase().padStart(6, "0")}`, `#${m[2].toLowerCase().padStart(6, "0")}`] : null;
}

let removeSection: (() => void) | null = null;

definePlugin({
    name: "FakeProfileThemes",
    description: "Allows profile theming by hiding the colors in your bio thanks to invisible 3y3 encoding",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "Alyxia Sother", id: "952185386350829688" },
        { name: "Remty", id: "335055032204656642" },
    ],
    settings,

    start() {
        removeSection = ui.profileSections.add("fake-profile-themes", {
            icon: "icons/PaintPalette.svg",
            label: "Fake Profile Theme",
            nitroFirst: settings.store.nitroFirst,
            async onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                if (!userId) return;
                const user = stores.user(userId);
                let profile = user;
                try {
                    const { body } = await RestAPI.get<{ user_profile?: Record<string, any> }>({
                        url: `/users/${userId}/profile`,
                        query: event.guildId ? { guild_id: event.guildId } : undefined,
                    });
                    profile = body?.user_profile ?? user;
                } catch {
                    // The cached profile may still contain theme colors.
                }
                const fake = typeof profile?.bio === "string" ? decode3y3(profile.bio) : null;
                const raw = profile?.theme_colors;
                const nitro = Array.isArray(raw) && raw.length >= 2
                    ? raw.slice(0, 2).map(color => `#${(Number(color) & 0xffffff).toString(16).padStart(6, "0")}`)
                    : null;
                const pair = settings.store.nitroFirst ? nitro ?? fake : fake ?? nitro;
                ui.profileSections.update("fake-profile-themes", { nitroFirst: settings.store.nitroFirst });
                if (!pair) {
                    native.showToast?.("This profile has no theme colors.", "info");
                    return;
                }
                ui.modals.confirm({
                    title: "Profile Theme",
                    body: `Primary ${pair[0]} · Accent ${pair[1]}`,
                    confirmText: "Copy 3y3",
                    onConfirm() {
                        native.copyToClipboard?.(encode3y3(pair[0], pair[1]));
                    },
                });
            },
        });
    },

    stop() {
        removeSection?.();
        removeSection = null;
    },

    commands: [
        {
            name: "faketheme",
            description: "Encode two hex colors into an invisible 3y3 bio string (or decode one)",
            usage: "/faketheme <#primary> <#accent> | /faketheme decode <bio>",
            execute(ctx) {
                if ((ctx.args[0] || "").toLowerCase() === "decode") {
                    const pair = decode3y3(ctx.rawArgs.slice(6));
                    messages.sendBotMessage(
                        ctx.channelId,
                        pair ? `Decoded 3y3 profile colors: primary=${pair[0]}, accent=${pair[1]}` : "No 3y3 profile colors found.",
                    );
                    return { cancel: true };
                }
                const c1 = (ctx.args[0] || "").replace(/^#/, "");
                const c2 = (ctx.args[1] || "").replace(/^#/, "");
                if (!/^[0-9a-fA-F]{6}$/.test(c1) || !/^[0-9a-fA-F]{6}$/.test(c2)) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /faketheme <#rrggbb> <#rrggbb>");
                    return { cancel: true };
                }
                const encoded = encode3y3(c1, c2);
                native.copyToClipboard?.(encoded);
                messages.sendBotMessage(ctx.channelId, `Copied invisible 3y3 tag for #${c1} / #${c2} to clipboard.`);
                return { cancel: true };
            },
        },
    ],
});
