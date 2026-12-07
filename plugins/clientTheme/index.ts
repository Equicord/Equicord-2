const { OptionType, definePlugin, definePluginSettings, native, storage, styles, userSettings } = equicord;

const COLOR_KEY = "color";
const DEFAULT_COLOR = "313338";
const STYLE_ID = "client-theme-color";

const COLOR_PRESETS = [
    "#1E1514", "#172019", "#13171B", "#1C1C28", "#402D2D",
    "#3A483D", "#344242", "#313D4B", "#2D2F47", "#322B42",
    "#3C2E42", "#422938", "#b6908f", "#bfa088", "#d3c77d",
    "#86ac86", "#88aab3", "#8693b5", "#8a89ba", "#ad94bb",
] as const;

function sanitizeHex(hex: string): string {
    const clean = hex.replace(/^#/, "").trim();
    if (/^[0-9a-fA-F]{6}$/.test(clean)) return clean.toLowerCase();
    if (/^[0-9a-fA-F]{3}$/.test(clean)) {
        return clean.split("").map(c => c + c).join("").toLowerCase();
    }
    return DEFAULT_COLOR;
}

function hexToHSL(hexCode: string): { hue: number; saturation: number; lightness: number; } {
    const r = parseInt(hexCode.substring(0, 2), 16) / 255;
    const g = parseInt(hexCode.substring(2, 4), 16) / 255;
    const b = parseInt(hexCode.substring(4, 6), 16) / 255;

    const cMax = Math.max(r, g, b);
    const cMin = Math.min(r, g, b);
    const delta = cMax - cMin;

    let hue: number;
    let saturation: number;
    let lightness = (cMax + cMin) / 2;

    if (delta === 0) {
        hue = 0;
        saturation = 0;
    } else {
        saturation = delta / (1 - Math.abs(2 * lightness - 1));
        if (cMax === r) hue = ((g - b) / delta) % 6;
        else if (cMax === g) hue = (b - r) / delta + 2;
        else hue = (r - g) / delta + 4;

        hue *= 60;
        if (hue < 0) hue += 360;
    }

    saturation *= 100;
    lightness *= 100;

    return {
        hue: Number(hue.toFixed(2)),
        saturation: Number(saturation.toFixed(2)),
        lightness: Number(lightness.toFixed(2)),
    };
}

function relativeLuminance(hexCode: string): number {
    const normalize = (x: number) => (x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4);
    const r = normalize(parseInt(hexCode.substring(0, 2), 16) / 255);
    const g = normalize(parseInt(hexCode.substring(2, 4), 16) / 255);
    const b = normalize(parseInt(hexCode.substring(4, 6), 16) / 255);
    return r * 0.2126 + g * 0.7152 + b * 0.0722;
}

function getStoredColor(): string {
    return sanitizeHex(storage.get<string>(COLOR_KEY, DEFAULT_COLOR));
}

function applyThemeColor(hex: string): void {
    const clean = sanitizeHex(hex);
    const { hue, saturation, lightness } = hexToHSL(clean);
    styles.register(
        STYLE_ID,
        `:root {\n    --equicord-client-theme: #${clean};\n    --theme-h: ${hue};\n    --theme-s: ${saturation}%;\n    --theme-l: ${lightness}%;\n}`,
    );
}

const settings = definePluginSettings({
    color: {
        type: OptionType.COMPONENT,
        description: "Client theme base hex color",
        render(): Equicord.UiNode {
            const currentHex = getStoredColor();
            const currentTheme = String(userSettings.get<string>("theme", "dark") || "dark");
            const isLightTheme = currentTheme === "light";
            const lum = relativeLuminance(currentHex);

            let contrastWarning = false;
            if ((isLightTheme && lum < 0.26) || (!isLightTheme && lum > 0.12)) {
                contrastWarning = true;
            }
            if (isLightTheme && lum > 0.65) {
                contrastWarning = true;
            }

            const children: Equicord.UiNode[] = [
                { type: "heading", title: "Theme Color", description: "Add a color to your Discord client theme (6-digit hex)." },
                {
                    type: "input",
                    id: "client-theme-color",
                    value: `#${currentHex}`,
                    placeholder: `#${DEFAULT_COLOR}`,
                    action: "set-color",
                },
                {
                    type: "row",
                    gap: 4,
                    wrap: true,
                    children: COLOR_PRESETS.map(preset => ({
                        type: "button" as const,
                        id: `preset-${preset.slice(1)}`,
                        label: preset,
                        icon: "icons/PaintPalette.svg",
                        variant: preset.slice(1).toLowerCase() === currentHex ? ("primary" as const) : ("secondary" as const),
                        size: "small" as const,
                        action: `preset:${preset.slice(1)}`,
                    })),
                },
            ];

            if (contrastWarning) {
                children.push({
                    type: "notice",
                    color: "warn",
                    text: `Selected color (#${currentHex}) may not contrast well with ${isLightTheme ? "Light" : "Dark"} mode text.`,
                });
            }

            return { type: "card", gap: 8, padding: 10, bordered: true, children };
        },
        onAction(action: string, value?: string) {
            let next: string | undefined;
            if (action === "set-color" && typeof value === "string") {
                const raw = value.replace(/^#/, "").trim();
                if (!/^[0-9a-fA-F]{3}$|^[0-9a-fA-F]{6}$/.test(raw)) {
                    native.showToast?.("Enter a valid 3 or 6 digit hex color (e.g. #313338).", "warning");
                    return;
                }
                next = sanitizeHex(raw);
            } else if (action.startsWith("preset:")) {
                next = sanitizeHex(action.slice(7));
            }
            if (next) {
                storage.set(COLOR_KEY, next);
                applyThemeColor(next);
            }
        },
    },
    resetColor: {
        type: OptionType.COMPONENT,
        description: "Reset client theme color to default",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "client-theme-reset",
                label: "Reset Theme Color",
                icon: "icons/Refresh.svg",
                variant: "secondary",
                action: "reset-color",
            };
        },
        onAction(action: string) {
            if (action === "reset-color") {
                storage.set(COLOR_KEY, DEFAULT_COLOR);
                applyThemeColor(DEFAULT_COLOR);
                native.showToast?.("Reset client theme color to default (#313338).", "info");
            }
        },
    },
});

definePlugin({
    name: "ClientTheme",
    description: "Recreation of the old client theme experiment. Add a color to your Discord client theme",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "Nuckyz", id: "235834946571337729" }],
    settings,

    start() {
        applyThemeColor(getStoredColor());
    },

    stop() {
        styles.unregister(STYLE_ID);
    },
});
