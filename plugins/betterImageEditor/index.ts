const { OptionType, definePlugin, definePluginSettings, dataStore, files, ui, native } = equicord;

interface CropState {
    zoomRatio: number;
    imageRotation: number;
    offsetRatio: { x: number; y: number; };
}

interface Entry {
    id: string;
    name: string;
    type?: string;
    kind: string;
    group: "original" | "cropped";
    sig: string;
    added: number;
    crop?: CropState;
    pinned?: boolean;
    used?: number;
    from?: string;
}

const INDEX = "index";
const FILENAME = "better-image-editor.json";
const libraryStore = dataStore.createStore("BetterImageEditor", "library");

const fileKey = (id: string) => `file:${id}`;
const thumbKey = (id: string) => `thumb:${id}`;
const isDataUrl = (value: unknown): value is string => typeof value === "string" && value.startsWith("data:");
const isSig = (value: unknown): value is string => typeof value === "string" && /^\d+:[0-9a-f]{64}$/.test(value);

function pluralise(count: number, word: string): string {
    return `${count} ${count === 1 ? word : `${word}s`}`;
}

function makeId(): string {
    return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

function byRecency(entries: Entry[]): Entry[] {
    return [...entries].sort((a, b) => (b.used ?? b.added) - (a.used ?? a.added));
}

function trim(entries: Entry[], limit: number): { kept: Entry[]; dropped: Entry[]; } {
    const counts = new Map<string, number>();
    const kept: Entry[] = [];
    const dropped: Entry[] = [];

    for (const entry of byRecency(entries)) {
        if (entry.pinned) {
            kept.push(entry);
            continue;
        }
        const shelf = `${entry.kind}:${entry.group}`;
        const nth = (counts.get(shelf) ?? 0) + 1;
        counts.set(shelf, nth);
        (nth <= limit ? kept : dropped).push(entry);
    }
    return { kept, dropped };
}

async function readIndex(): Promise<Entry[]> {
    const entries = await libraryStore.get<Entry[]>(INDEX);
    return Array.isArray(entries) ? entries : [];
}

async function writeIndex(entries: Entry[]): Promise<void> {
    await libraryStore.set(INDEX, entries);
}

async function forgetBlobs(ids: string[]): Promise<void> {
    if (!ids.length) return;
    await libraryStore.delMany(ids.flatMap(id => [fileKey(id), thumbKey(id)]));
}

async function forgetCrops(): Promise<number> {
    const entries = await readIndex();
    const framed = entries.filter(entry => entry.crop);
    for (const entry of framed) delete entry.crop;
    await writeIndex(entries);
    return framed.length;
}

async function exportAll(): Promise<string> {
    const entries = await readIndex();
    const pictures: Array<Entry & { file: string; thumb: string; }> = [];
    for (const entry of entries) {
        const [file, thumb] = await Promise.all([
            libraryStore.get<string>(fileKey(entry.id)),
            libraryStore.get<string>(thumbKey(entry.id)),
        ]);
        if (!isDataUrl(file) || !isDataUrl(thumb)) continue;
        pictures.push({ ...entry, file, thumb });
    }
    return JSON.stringify({ format: "BetterImageEditor", version: 2, pictures }, null, 4);
}

async function importAll(json: string, limit: number): Promise<number> {
    const parsed = JSON.parse(json);
    if (parsed?.format !== "BetterImageEditor" || !Array.isArray(parsed.pictures)) {
        throw new Error("that file is not a picture library");
    }

    const sigById = new Map<string, string>(
        parsed.pictures
            .filter((p: any) => p && typeof p.id === "string" && typeof p.sig === "string")
            .map((p: Entry) => [p.id, p.sig]),
    );

    const entries = await readIndex();
    const known = new Set(entries.map(e => `${e.kind}:${e.group}:${e.sig}`));
    const imported: Entry[] = [];

    try {
        for (const raw of parsed.pictures) {
            if (!raw || typeof raw !== "object") continue;
            const { file, thumb, ...picture } = raw as Record<string, any>;
            if (
                typeof picture.name !== "string"
                || typeof picture.kind !== "string"
                || typeof picture.sig !== "string"
                || typeof picture.added !== "number"
                || (picture.group !== "original" && picture.group !== "cropped")
                || !isDataUrl(file)
                || !isDataUrl(thumb)
            ) {
                continue;
            }
            const shelfKey = `${picture.kind}:${picture.group}:${picture.sig}`;
            if (known.has(shelfKey)) continue;

            const id = makeId();
            known.add(shelfKey);
            await libraryStore.setMany([[fileKey(id), file], [thumbKey(id), thumb]]);
            imported.push({
                id,
                name: picture.name,
                type: typeof picture.type === "string" ? picture.type : undefined,
                kind: picture.kind,
                group: picture.group,
                sig: picture.sig,
                added: picture.added,
                crop: picture.crop && typeof picture.crop === "object" ? picture.crop : undefined,
                pinned: typeof picture.pinned === "boolean" ? picture.pinned : undefined,
                used: typeof picture.used === "number" ? picture.used : undefined,
                from: isSig(picture.from) ? picture.from : sigById.get(picture.from),
            });
        }
    } catch (err) {
        await forgetBlobs(imported.map(e => e.id));
        throw err;
    }

    const { kept, dropped } = trim([...entries, ...imported], limit);
    await writeIndex(kept);
    await forgetBlobs(dropped.map(e => e.id));
    return kept.filter(entry => imported.includes(entry)).length;
}

async function exportLibrary(): Promise<void> {
    try {
        const content = await exportAll();
        const saved = await files.saveJson(FILENAME, content);
        if (saved) {
            native.showToast?.("Exported your picture library", "success");
        }
    } catch (err) {
        console.error("[BetterImageEditor] could not export the library", err);
        native.showToast?.("Could not export your pictures", "critical");
    }
}

async function importLibrary(): Promise<void> {
    try {
        const json = await files.pickJson();
        if (!json) return;
        const added = await importAll(json, settings.store.librarySize);
        native.showToast?.(
            added ? `Added ${pluralise(added, "picture")}` : "Nothing new in that file",
            "success",
        );
    } catch (err) {
        console.error("[BetterImageEditor] could not import the library", err);
        native.showToast?.("Could not read that file", "critical");
    }
}

const settings = definePluginSettings({
    librarySize: {
        type: OptionType.SLIDER,
        description: "How many pictures to keep on each shelf.",
        markers: [6, 12, 24, 48, 100],
        default: 24,
    },
    rememberCrop: {
        type: OptionType.BOOLEAN,
        description: "Restore the zoom and position you last used for a picture.",
        default: true,
    },
    forgetFraming: {
        type: OptionType.COMPONENT,
        description: "Drop every remembered crop and open each picture the way Discord would.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "bie-forget",
                label: "Forget remembered framing",
                tooltip: "Clear remembered zoom and position for all saved pictures",
                icon: "icons/Crop.svg",
                variant: "secondary",
                action: "forget-framing",
            };
        },
        onAction(action: string) {
            if (action !== "forget-framing") return;
            ui.modals.confirm({
                title: "Forget every remembered crop?",
                body: "Your pictures stay. Each one opens unframed from now on, until you crop it again.",
                confirmText: "Forget",
                onConfirm() {
                    void forgetCrops()
                        .then(count => native.showToast?.(
                            count ? `Forgot the framing on ${pluralise(count, "picture")}` : "Nothing was framed",
                            "success",
                        ))
                        .catch(err => console.error("[BetterImageEditor] could not forget the remembered crops", err));
                },
            });
        },
    },
    saveCropped: {
        type: OptionType.BOOLEAN,
        description: "Keep a copy of each picture after you crop it.",
        default: true,
    },
    askBeforeSavingCropped: {
        type: OptionType.BOOLEAN,
        description: "Ask first, instead of keeping the cropped copy automatically.",
        default: false,
    },
    transfer: {
        type: OptionType.COMPONENT,
        description: "Carry your pictures, and how each one is framed, to another device.",
        render(): Equicord.UiNode {
            return {
                type: "row",
                gap: 8,
                children: [
                    {
                        type: "button",
                        id: "bie-export",
                        label: "Export to a file",
                        tooltip: "Export saved pictures and crops as JSON",
                        icon: "icons/CloudDownload.svg",
                        variant: "secondary",
                        action: "export",
                    },
                    {
                        type: "button",
                        id: "bie-import",
                        label: "Import from a file",
                        tooltip: "Import saved pictures and crops from JSON",
                        icon: "icons/CloudUpload.svg",
                        variant: "secondary",
                        action: "import",
                    },
                ],
            };
        },
        onAction(action: string) {
            if (action === "export") void exportLibrary();
            else if (action === "import") void importLibrary();
        },
    },
    clearLibrary: {
        type: OptionType.COMPONENT,
        description: "Throw away every picture you have saved.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "bie-clear",
                label: "Clear saved pictures",
                tooltip: "Delete all saved pictures and remembered crops",
                icon: "icons/Trash.svg",
                variant: "danger_secondary",
                color: "danger",
                action: "clear-library",
            };
        },
        onAction(action: string) {
            if (action !== "clear-library") return;
            ui.modals.confirm({
                title: "Clear saved pictures?",
                body: "Every picture you have saved here goes, along with the crop remembered for each one. Discord's own archive and your current avatar and banner are not touched.",
                confirmText: "Clear",
                onConfirm() {
                    void libraryStore.clear()
                        .then(() => native.showToast?.("Cleared saved pictures", "success"))
                        .catch(err => console.error("[BetterImageEditor] could not clear the library", err));
                },
            });
        },
    },
});

definePlugin({
    name: "BetterImageEditor",
    description: "Keeps a shelf of your pictures in the avatar and banner editor, and remembers how you cropped each one.",
    authors: [{ name: "heart_menace", id: "281162701303185408" }],
    settings,
});
