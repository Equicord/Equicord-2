const { OptionType, definePlugin, definePluginSettings, native, storage, ui, messages } = equicord;

type PackKind = "sticker" | "emoji";

type Pack = {
    id: string;
    kind?: PackKind;
    name: string;
    author?: string;
    stickers: string[];
};

const packsKey = "lineStickerPacks";
let packInput = "";
let selectedPack = "";
let busy = false;
let removeChatButton: (() => void) | null = null;

function packs(): Pack[] {
    const raw = storage.get<Pack[]>(packsKey, []);
    return Array.isArray(raw) ? raw : [];
}

function parsePackSource(value: string): { id: string; kind: PackKind } | null {
    const trimmed = value.trim();
    const stickerUrl = /^https:\/\/store\.line\.me\/stickershop\/product\/([a-z0-9]+)(?:\/[^?#]*)?(?:[?#].*)?$/i.exec(trimmed);
    if (stickerUrl) return { id: stickerUrl[1], kind: "sticker" };

    const emojiUrl = /^https:\/\/store\.line\.me\/emojishop\/product\/([a-z0-9]+)(?:\/[^?#]*)?(?:[?#].*)?$/i.exec(trimmed);
    if (emojiUrl) return { id: emojiUrl[1], kind: "emoji" };

    if (/^\d{1,18}$/.test(trimmed)) return { id: trimmed, kind: "sticker" };
    if (/^[a-f0-9]{16,32}$/i.test(trimmed)) return { id: trimmed, kind: "emoji" };
    return null;
}

function decodeHtml(text: string): string {
    return text.replace(/&(?:quot|amp|lt|gt|apos|#39|#34);/g, token => ({
        "&quot;": '"',
        "&amp;": "&",
        "&lt;": "<",
        "&gt;": ">",
        "&apos;": "'",
        "&#39;": "'",
        "&#34;": '"',
    })[token] ?? token);
}

function extractLineAssets(html: string, kind: PackKind): { name: string; author?: string; stickers: string[] } {
    const titleRe = kind === "emoji"
        ? /data-test=["']emoji-name-title["'][^>]*>([^<]+)/
        : /data-test=["']sticker-name-title["'][^>]*>([^<]+)/;
    const authorRe = kind === "emoji"
        ? /data-test=["']emoji-author["'][^>]*>([^<]+)/
        : /data-test=["']sticker-author["'][^>]*>([^<]+)/;

    const name = decodeHtml(titleRe.exec(html)?.[1]?.trim() || "");
    const author = decodeHtml(authorRe.exec(html)?.[1]?.trim() || "") || undefined;
    const assets = new Set<string>();

    for (const tag of html.matchAll(/<li\b[^>]+>/g)) {
        const raw = tag[0];
        const isItem = kind === "emoji"
            ? raw.includes("FnStickerPreviewItem") || /data-test=["']emoji-item["']/.test(raw)
            : /data-test=["']sticker-item["']/.test(raw) || raw.includes("FnStickerPreviewItem");
        if (!isItem) continue;
        const data = /\bdata-preview=(["'])(.*?)\1/.exec(raw)?.[2];
        if (!data) continue;
        try {
            const item = JSON.parse(decodeHtml(data));
            for (const candidate of [item.animationUrl, item.staticUrl, item.fallbackStaticUrl]) {
                if (typeof candidate === "string" && /^https:\/\/stickershop\.line-scdn\.net\//.test(candidate)) {
                    assets.add(candidate);
                    break;
                }
            }
        } catch {
            // Skip malformed preview entries without failing the entire pack.
        }
    }

    return { name, author, stickers: [...assets] };
}

async function install(value: string): Promise<void> {
    if (busy) return;
    const parsed = parsePackSource(value);
    if (!parsed) {
        native.showToast?.("Enter a LINE sticker/emoji pack ID or store.line.me URL.", "warning");
        return;
    }
    busy = true;
    try {
        const shop = parsed.kind === "emoji" ? "emojishop" : "stickershop";
        const reply = await fetch(`https://store.line.me/${shop}/product/${parsed.id}/en`);
        if (!reply.ok) throw new Error(`HTTP ${reply.status}`);
        const html = await reply.text();
        const extracted = extractLineAssets(html, parsed.kind);
        if (!extracted.stickers.length) throw new Error("No eligible stickers found");

        const packName = extracted.name || `LINE ${parsed.kind} pack ${parsed.id}`;
        const nextPack: Pack = {
            id: parsed.id,
            kind: parsed.kind,
            name: packName,
            author: extracted.author,
            stickers: extracted.stickers,
        };
        storage.set(packsKey, [...packs().filter(p => p.id !== parsed.id), nextPack]);
        selectedPack = parsed.id;
        packInput = "";
        native.showToast?.(`Installed ${packName} (${extracted.stickers.length} stickers).`, "success");
    } catch {
        native.showToast?.("Could not load this LINE sticker pack.", "warning");
    } finally {
        busy = false;
    }
}

const settings = definePluginSettings({
    promptToUpload: {
        type: OptionType.BOOLEAN,
        description: "Inserts the sticker into your chatbar instead of sending immediately",
        default: false,
    },
    packs: {
        type: OptionType.COMPONENT,
        description: "Packs",
        render(): Equicord.UiNode {
            const installed = packs();
            const selected = installed.find(pack => pack.id === selectedPack) ?? installed[0];
            return {
                type: "stack",
                gap: 8,
                children: [
                    {
                        type: "input",
                        id: "line-pack-input",
                        value: packInput,
                        placeholder: "LINE sticker/emoji store URL or pack ID",
                        action: "input",
                    },
                    {
                        type: "button",
                        id: "line-pack-install",
                        label: busy ? "Importing..." : "Import pack",
                        icon: "icons/Download.svg",
                        variant: "primary",
                        action: "install",
                        disabled: busy,
                    },
                    ...(selected
                        ? [
                            {
                                type: "select",
                                id: "line-pack-list",
                                value: selected.id,
                                action: "select",
                                options: installed.map(pack => ({
                                    label: `${pack.name} (${pack.stickers.length})`,
                                    value: pack.id,
                                })),
                            },
                            {
                                type: "text",
                                text: `${selected.stickers.length} stickers${selected.author ? ` by ${selected.author}` : ""}. Send with /linesticker ${selected.id} <number>.`,
                                color: "muted",
                            },
                            {
                                type: "button",
                                id: "line-pack-remove",
                                label: "Remove selected pack",
                                icon: "icons/Trash.svg",
                                variant: "danger",
                                action: `remove:${selected.id}`,
                            },
                        ] as Equicord.UiNode[]
                        : [{
                            type: "text",
                            text: "No LINE sticker or emoji packs installed yet.",
                            color: "muted",
                        }] as Equicord.UiNode[]),
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "input") packInput = value ?? "";
            if (action === "install") void install(packInput);
            if (action === "select" && value) selectedPack = value;
            if (action.startsWith("remove:")) {
                const removeId = action.slice(7);
                const remaining = packs().filter(pack => pack.id !== removeId);
                storage.set(packsKey, remaining);
                if (selectedPack === removeId) {
                    selectedPack = remaining[0]?.id ?? "";
                }
                native.showToast?.("Removed LINE sticker pack.", "info");
            }
        },
    },
});

definePlugin({
    name: "MoreStickers",
    description: "Adds sticker packs from other social media platforms. (e.g. LINE)",
    tags: ["Chat", "Emotes", "Media"],
    authors: [
        { name: "Leko", id: "108153734541942784" },
        { name: "ArjixWasTaken", id: "674710789138939916" },
    ],
    settings,

    start() {
        removeChatButton = ui.chatButtons.add("more-stickers", {
            icon: "icons/StickerPlus.svg",
            tooltip: "MoreStickers (LINE Packs)",
            active: false,
            color: "default",
            onClick() {
                const installed = packs();
                if (!installed.length) {
                    ui.modals.alert(
                        "MoreStickers",
                        "No LINE sticker or emoji packs installed yet.\nOpen Plugin Settings → MoreStickers to import a store.line.me pack URL or ID.",
                    );
                    return;
                }
                const lines = installed.map(p => `• ${p.name} (ID: ${p.id}) — ${p.stickers.length} items\n  Use: /linesticker ${p.id} <1-${p.stickers.length}>`);
                ui.modals.alert(`Installed LINE Packs (${installed.length})`, lines.join("\n"));
            },
        });
    },

    stop() {
        removeChatButton?.();
        removeChatButton = null;
    },

    commands: [{
        name: "linesticker",
        usage: "/linesticker <pack ID | list> [sticker number]",
        description: "Share a sticker from an installed LINE pack",
        execute(ctx) {
            const [pack, index] = ctx.args;
            const installed = packs();
            if (!pack || pack.toLowerCase() === "list") {
                if (!installed.length) {
                    messages.sendBotMessage(ctx.channelId, "No LINE packs installed. Import one in MoreStickers settings.");
                } else {
                    const summary = installed.map(p => `• ${p.name}: /linesticker ${p.id} <1-${p.stickers.length}>`).join("\n");
                    messages.sendBotMessage(ctx.channelId, `Installed LINE packs:\n${summary}`);
                }
                return { cancel: true };
            }
            const item = installed.find(p => p.id === pack);
            const num = Number(index);
            const url = item && Number.isInteger(num) && num >= 1 ? item.stickers[num - 1] : undefined;
            if (!url) {
                native.showToast?.("Choose an installed LINE pack and a valid sticker number.", "warning");
                return { cancel: true };
            }
            if (settings.store.promptToUpload) {
                if (native.copyToClipboard?.(url)) native.showToast?.("Sticker link copied.");
                return { cancel: true };
            }
            return { content: url };
        },
    }],
});
