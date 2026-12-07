const { OptionType, definePlugin, definePluginSettings, storage, ui, native } = equicord;

const FMT_KEY = "format";
const DEFAULT_FMT = "{equicordIcon} Equicord {equicordVersion} ({equicordHash})";

function formatBanner(template: string): string {
    const info = native.getDebugInfo?.();
    return template
        .replace(/\{equicordIcon\}/g, "◆")
        .replace(/\{equicordVersion\}/g, info?.equicordVersion || "dev")
        .replace(/\{equicordHash\}/g, info?.gitHash || "unknown")
        .replace(/\{os\}/g, info?.os || "unknown")
        .replace(/\{arch\}/g, info?.arch || "unknown");
}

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
        const template = storage.get<string>(FMT_KEY, DEFAULT_FMT);
        removeSlot = ui.headerBar.add("discord-dev-banner", {
            icon: "icons/Bug.svg",
            label: formatBanner(template),
            onClick() {
                const info = native.getDebugInfo?.();
                const rendered = formatBanner(storage.get<string>(FMT_KEY, DEFAULT_FMT));
                const details = info
                    ? [
                        rendered,
                        `Version: ${info.equicordVersion} (${info.gitHash})`,
                        `Platform: ${info.os}/${info.arch}`,
                        `Plugins: ${info.enabledCount}/${info.totalPlugins} enabled (${info.userplugins.length} userplugins)`,
                        `Commands: ${info.commandCount} | Styles: ${info.styleCount} | Badges: ${info.badgeCount}`,
                    ].join("\n")
                    : rendered;
                const copyText = info?.summary || details;
                native.copyToClipboard?.(copyText);
                native.showToast?.("Copied build & debug info to clipboard.", "success");
                ui.modals.alert("Discord Dev Banner — Build Info", details);
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
