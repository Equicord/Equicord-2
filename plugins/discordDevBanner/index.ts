const { OptionType, definePlugin, definePluginSettings, storage, ui } = equicord;

const FMT_KEY = "format";
const DEFAULT_FMT = "{equicordIcon} Equicord {equicordVersion} ({equicordHash})";

const settings = definePluginSettings({
    format: {
        type: OptionType.COMPONENT,
        description: "Developer banner format template",
        restartNeeded: true,
        render(): Equicord.UiNode {
            return {
                type: "input",
                id: "dev-banner-fmt",
                value: storage.get<string>(FMT_KEY, DEFAULT_FMT),
                placeholder: DEFAULT_FMT,
                action: "set-format",
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-format" && typeof value === "string") {
                storage.set(FMT_KEY, value.trim() || DEFAULT_FMT);
            }
        },
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "DiscordDevBanner",
    description: "Enables the Discord developer banner, in which displays the build-ID",
    tags: ["Appearance", "Console", "Developers"],
    authors: [
        { name: "krystalskullofficial", id: "929208515883569182" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    start() {
        removeSlot = ui.headerBar.add("discord-dev-banner", {
            label: storage.get<string>(FMT_KEY, DEFAULT_FMT),
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
