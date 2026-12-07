const { OptionType, definePlugin, definePluginSettings, native, storage } = equicord;

type Pack = {
    id: string;
    name: string;
    stickers: string[];
};

const packsKey = "lineStickerPacks";
let packInput = "";
let selectedPack = "";
let busy = false;

function packs() {
    return storage.get<Pack[]>(packsKey, []);
}

function packId(value: string) {
    return /^(\d{1,18})$/.exec(value)?.[1]
        ?? /^https:\/\/store\.line\.me\/stickershop\/product\/(\d{1,18})(?:\/[^?#]*)?(?:[?#].*)?$/.exec(value)?.[1];
}

function decode(text: string) {
    return text.replace(/&(?:quot|amp|lt|gt|apos|#39|#34);/g, token => ({
        "&quot;": '"', "&amp;": "&", "&lt;": "<", "&gt;": ">", "&apos;": "'", "&#39;": "'", "&#34;": '"',
    })[token] ?? token);
}

async function install(value: string) {
    if (busy) return;
    const id = packId(value.trim());
    if (!id) {
        native.showToast?.("Enter a LINE sticker pack ID or store URL.", "warning");
        return;
    }
    busy = true;
    try {
        const reply = await fetch(`https://store.line.me/stickershop/product/${id}/en`);
        if (!reply.ok) throw new Error("Pack unavailable");
        const html = await reply.text();
        const name = decode(/data-test=["']sticker-name-title["'][^>]*>([^<]+)/.exec(html)?.[1]?.trim() || `LINE pack ${id}`);
        const assets = new Set<string>();
        for (const tag of html.matchAll(/<li\b[^>]+>/g)) {
            if (!tag[0].includes('data-test="sticker-item"')) continue;
            const data = /\bdata-preview=(["'])(.*?)\1/.exec(tag[0])?.[2];
            if (!data) continue;
            try {
                const item = JSON.parse(decode(data));
                for (const candidate of [item.animationUrl, item.staticUrl]) {
                    if (typeof candidate === "string" && /^https:\/\/stickershop\.line-scdn\.net\//.test(candidate)) {
                        assets.add(candidate);
                        break;
                    }
                }
            } catch {
                // One malformed preview should not discard the rest of the pack.
            }
        }
        if (!assets.size) throw new Error("No eligible stickers found");
        storage.set(packsKey, [...packs().filter(pack => pack.id !== id), { id, name, stickers: [...assets] }]);
        selectedPack = id;
        packInput = "";
        native.showToast?.(`Installed ${name} (${assets.size} stickers).`, "success");
    } catch {
        native.showToast?.("Could not load this LINE sticker pack.", "warning");
    } finally {
        busy = false;
    }
}

const settings = definePluginSettings({
    promptToUpload: {
        type: OptionType.BOOLEAN,
        description: "Copy the sticker link for pasting instead of sending it directly.",
        default: false,
    },
    packs: {
        type: OptionType.COMPONENT,
        description: "Import and manage LINE sticker packs.",
        render(): Equicord.UiNode {
            const installed = packs();
            const selected = installed.find(pack => pack.id === selectedPack) ?? installed[0];
            return {
                type: "stack",
                children: [
                    { type: "input", id: "line-pack-input", value: packInput, placeholder: "LINE pack URL or ID", action: "input" },
                    { type: "button", id: "line-pack-install", label: "Import pack", action: "install", disabled: busy },
                    ...(selected ? [
                        { type: "select", id: "line-pack-list", value: selected.id, action: "select", options: installed.map(pack => ({ label: pack.name, value: pack.id })) },
                        { type: "text", text: `${selected.stickers.length} stickers. Send one with /linesticker ${selected.id} <number>.` },
                        { type: "button", id: "line-pack-remove", label: "Remove selected pack", action: `remove:${selected.id}` },
                    ] as Equicord.UiNode[] : []),
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "input") packInput = value ?? "";
            if (action === "install") void install(packInput);
            if (action === "select" && value) selectedPack = value;
            if (action.startsWith("remove:")) storage.set(packsKey, packs().filter(pack => pack.id !== action.slice(7)));
        },
    },
});

definePlugin({
    name: "MoreStickers",
    description: "Import LINE sticker packs and share their stickers in chat.",
    tags: ["Chat", "Emotes", "Media"],
    authors: [
        { name: "Leko", id: "108153734541942784" },
        { name: "ArjixWasTaken", id: "674710789138939916" },
    ],
    settings,
    commands: [{
        name: "linesticker",
        usage: "/linesticker <pack ID> <sticker number>",
        description: "Share a sticker from an installed LINE pack",
        execute(ctx) {
            const [pack, index] = ctx.args;
            const url = packs().find(item => item.id === pack)?.stickers[Number(index) - 1];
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
