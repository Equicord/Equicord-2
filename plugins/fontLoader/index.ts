const { OptionType, definePlugin, definePluginSettings, styles, native } = equicord;

const STYLE_ID = "font-loader-google";

interface GoogleFontResult {
    family: string;
    displayName: string;
    authors: string[];
}

let searchQuery = "";
let searchResults: GoogleFontResult[] = [];
let searching = false;

function sanitizeFamily(family: string): string {
    return family.replace(/["'\\;{}<>]/g, "").trim();
}

function fontImport(family: string, weights: string): string {
    return `@import url("https://fonts.googleapis.com/css2?family=${encodeURIComponent(family)}:wght@${weights}&display=swap");`;
}

function applyFont(family: string): void {
    const clean = sanitizeFamily(family);
    if (!clean) {
        styles.unregister(STYLE_ID);
        return;
    }
    const codeCss = settings.store.applyOnCodeBlocks ? `--font-code: '${clean}', monospace !important;` : "";
    styles.register(
        STYLE_ID,
        `${fontImport(clean, "300;400;500;600;700")}\n* { --font-primary: '${clean}', sans-serif !important; --font-display: '${clean}', sans-serif !important; --font-headline: '${clean}', sans-serif !important; ${codeCss} }`,
    );
}

async function searchGoogleFonts(query: string): Promise<GoogleFontResult[]> {
    const trimmed = query.trim();
    if (!trimmed) return [];
    try {
        const response = await fetch("https://fonts.google.com/$rpc/fonts.fe.catalog.actions.metadata.MetadataService/FontSearch", {
            method: "POST",
            headers: {
                "content-type": "application/json+protobuf",
                "x-user-agent": "grpc-web-javascript/0.1",
            },
            body: JSON.stringify([[trimmed, null, null, null, null, null, 1], [5], null, 16]),
        });
        if (!response.ok) return [];
        const data = await response.json();
        if (!Array.isArray(data?.[1])) return [];
        return data[1]
            .map((entry: [string, any[]]) => {
                const fontData = entry?.[1];
                if (!Array.isArray(fontData) || typeof fontData[0] !== "string") return null;
                return {
                    family: fontData[0],
                    displayName: typeof fontData[1] === "string" ? fontData[1] : fontData[0],
                    authors: Array.isArray(fontData[2]) ? fontData[2].filter((a: unknown): a is string => typeof a === "string") : [],
                };
            })
            .filter((item: GoogleFontResult | null): item is GoogleFontResult => item !== null)
            .slice(0, 10);
    } catch {
        return [];
    }
}

const settings = definePluginSettings({
    selectedFont: {
        type: OptionType.STRING,
        description: "Currently selected font",
        default: "",
        hidden: true,
    },
    fontSearch: {
        type: OptionType.COMPONENT,
        description: "Search and select Google Fonts",
        render(): Equicord.UiNode {
            const current = settings.store.selectedFont;
            const children: Equicord.UiNode[] = [
                { type: "heading", title: "Search Google Fonts", description: "Enter a Google Font family or search the Google Fonts catalog." },
            ];
            if (current) {
                children.push({
                    type: "row",
                    gap: 8,
                    justify: "between",
                    children: [
                        { type: "text", text: `Current font: ${current}`, weight: 600 },
                        {
                            type: "button",
                            id: "font-loader-clear",
                            label: "Reset Font",
                            icon: "icons/Refresh.svg",
                            variant: "secondary",
                            size: "small",
                            action: "clear-font",
                        },
                    ],
                });
            }
            children.push(
                {
                    type: "row",
                    gap: 8,
                    children: [
                        {
                            type: "input",
                            id: "font-loader-input",
                            value: searchQuery || current,
                            placeholder: "Search fonts (e.g. Inter, JetBrains Mono)",
                            action: "set-font",
                        },
                        {
                            type: "button",
                            id: "font-loader-search",
                            label: searching ? "Searching..." : "Search",
                            icon: "icons/MagnifyingGlass.svg",
                            variant: "primary",
                            size: "small",
                            disabled: searching,
                            action: "search-google",
                        },
                    ],
                },
            );
            if (!current) {
                children.push({
                    type: "button",
                    id: "font-loader-clear",
                    label: "Reset Font",
                    icon: "icons/Refresh.svg",
                    variant: "secondary",
                    size: "small",
                    action: "clear-font",
                });
            }
            if (searchResults.length > 0) {
                children.push({ type: "divider" });
                for (const font of searchResults) {
                    const authorSuffix = font.authors.length ? ` — by ${font.authors.join(", ")}` : "";
                    children.push({
                        type: "button",
                        id: `font-result-${font.family}`,
                        label: `${font.displayName}${authorSuffix}`,
                        variant: current === font.family ? "primary" : "secondary",
                        size: "small",
                        action: `select-font:${font.family}`,
                    });
                }
            }
            return { type: "stack", gap: 8, children };
        },
        onAction(action: string, value?: string) {
            if (action === "set-font" && typeof value === "string") {
                const clean = sanitizeFamily(value);
                searchQuery = clean;
                settings.store.selectedFont = clean;
                applyFont(clean);
            } else if (action === "search-google") {
                const q = (value ?? searchQuery ?? settings.store.selectedFont).trim();
                searchQuery = q;
                if (!q) {
                    searchResults = [];
                    return;
                }
                searching = true;
                void searchGoogleFonts(q).then(results => {
                    searchResults = results;
                    searching = false;
                    if (!results.length) native.showToast?.(`FontLoader: no Google Fonts found for "${q}"`, "info");
                });
            } else if (action.startsWith("select-font:")) {
                const family = sanitizeFamily(action.slice("select-font:".length));
                if (!family) return;
                searchQuery = family;
                settings.store.selectedFont = family;
                applyFont(family);
                native.showToast?.(`FontLoader: applied "${family}"`, "success");
            } else if (action === "clear-font") {
                searchQuery = "";
                searchResults = [];
                settings.store.selectedFont = "";
                applyFont("");
            }
        },
    },
    applyOnCodeBlocks: {
        type: OptionType.BOOLEAN,
        description: "Apply the font to code blocks",
        default: false,
        onChange() {
            applyFont(settings.store.selectedFont);
        },
    },
});

definePlugin({
    name: "FontLoader",
    description: "Loads any font from Google Fonts",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "vMohammad", id: "840854894881538079" }],
    settings,

    start() {
        applyFont(settings.store.selectedFont);
    },

    stop() {
        styles.unregister(STYLE_ID);
        searchQuery = "";
        searchResults = [];
        searching = false;
    },
});
