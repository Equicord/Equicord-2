import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, messages, native } = equicord;

const SERVICE_OPTIONS = [
    { label: "Zipline", value: "zipline", default: true },
    { label: "E-Z Host", value: "ezhost" },
    { label: "Nest", value: "nest" },
    { label: "Encrypting.host", value: "encryptinghost" },
    { label: "S3-Compatible", value: "s3" },
    { label: "Catbox.moe", value: "catbox" },
    { label: "0x0.st", value: "0x0" },
    { label: "Litterbox", value: "litterbox" },
    { label: "GoFile", value: "gofile" },
    { label: "tmpfiles.org", value: "tmpfiles" },
    { label: "buzzheavier.com", value: "buzzheavier" },
    { label: "temp.sh", value: "tempsh" },
    { label: "filebin.net", value: "filebin" },
    { label: "PixelVault", value: "pixelvault" },
    { label: "PixelDrain", value: "pixeldrain" },
    { label: "ShareX Custom Uploader", value: "sharex" },
    { label: "WebDAV (Nextcloud/Owncloud)", value: "webdav" },
] as const;

const SERVICE_LABELS: Record<string, string> = {
    zipline: "Zipline",
    nest: "Nest",
    ezhost: "E-Z Host",
    encryptinghost: "Encrypting.host",
    s3: "S3-Compatible",
    catbox: "Catbox",
    "0x0": "0x0.st",
    litterbox: "Litterbox",
    sharex: "ShareX Custom Uploader",
    gofile: "GoFile",
    tmpfiles: "tmpfiles.org",
    buzzheavier: "buzzheavier.com",
    tempsh: "temp.sh",
    filebin: "filebin.net",
    pixelvault: "PixelVault",
    pixeldrain: "PixelDrain",
    webdav: "WebDAV",
};

const DEFAULT_FALLBACK_ORDER = [
    "zipline", "ezhost", "nest", "encryptinghost", "s3", "catbox", "0x0",
    "litterbox", "gofile", "tmpfiles", "buzzheavier", "tempsh", "filebin",
    "pixelvault", "pixeldrain", "webdav", "sharex",
].join(",");

const VIDEO_EXTS = new Set(["mp4", "webm", "mov", "mkv", "avi", "m4v"]);

function getServiceLabel(service = String(settings.store.serviceType || "zipline")): string {
    return SERVICE_LABELS[service] ?? service;
}

function getUrlExtension(url: string): string | undefined {
    const pathname = URL.parse(url)?.pathname ?? url;
    const base = pathname.split("/").pop() ?? "";
    const dot = base.lastIndexOf(".");
    if (dot < 1 || dot === base.length - 1) return undefined;
    const ext = base.slice(dot + 1).toLowerCase();
    return ext.length <= 10 ? ext : undefined;
}

function isAllowedUrlFileType(url: string): boolean {
    const raw = (settings.store.uploadAllowedFileTypes || "").trim();
    if (!raw) return true;
    const allowed = new Set(raw.split(/[\s,;]+/).map(s => s.trim().toLowerCase()).filter(Boolean));
    if (allowed.size === 0) return true;
    const ext = getUrlExtension(url);
    return ext !== undefined && allowed.has(ext);
}

function finalizeUrl(rawUrl: string): string {
    let url = rawUrl.trim();
    if (settings.store.stripQueryParams) {
        const parsed = URL.parse(url);
        if (parsed) {
            parsed.search = "";
            url = parsed.href;
        }
    }
    if (settings.store.embedProxyEnabled) {
        const ext = getUrlExtension(url);
        if (ext && VIDEO_EXTS.has(ext)) {
            if (settings.store.embedProxyService === "nfp") {
                url = `https://discord.nfp.is/?v=${encodeURIComponent(url)}`;
            } else if (settings.store.corsProxyUrl?.trim()) {
                const proxy = settings.store.corsProxyUrl.trim().replace(/\/+$/, "");
                url = `${proxy}?url=${encodeURIComponent(url)}`;
            }
        }
    }
    return settings.store.autoFormat ? `<${url}>` : url;
}

async function uploadRemoteUrl(sourceUrl: string): Promise<void> {
    if (!/^https:\/\/\S+$/i.test(sourceUrl)) {
        native.showToast?.("FileUpload: provide a valid https:// URL to upload.", "warning");
        return;
    }
    if (!isAllowedUrlFileType(sourceUrl)) {
        native.showToast?.("File type not allowed by current filter", "critical");
        return;
    }

    const service = String(settings.store.serviceType || "catbox");
    const useLitterbox = service === "litterbox";
    const endpoint = useLitterbox
        ? "https://litterbox.catbox.moe/resources/internals/api.php"
        : "https://catbox.moe/user/api.php";

    const params = new URLSearchParams({ reqtype: "urlupload", url: sourceUrl });
    if (useLitterbox) {
        params.set("time", String(settings.store.litterboxExpiry || "24h"));
    } else if (settings.store.catboxUserhash) {
        params.set("userhash", settings.store.catboxUserhash);
    }

    const proxy = (settings.store.corsProxyUrl || "").trim().replace(/\/+$/, "");
    const requestUrl = proxy && proxy !== "none" ? `${proxy}?url=${encodeURIComponent(endpoint)}` : endpoint;

    try {
        const res = await fetch(requestUrl, {
            method: "POST",
            headers: { "Content-Type": "application/x-www-form-urlencoded" },
            body: params.toString(),
        });
        const cleaned = (await res.text()).trim();
        if (!res.ok || !cleaned.startsWith("https://")) {
            native.showToast?.(`FileUpload: upload failed (${cleaned.slice(0, 80) || res.status})`, "critical");
            return;
        }
        const out = finalizeUrl(cleaned);
        if (settings.store.autoCopy) {
            native.copyToClipboard?.(out);
            native.showToast?.("Upload successful, URL copied to clipboard", "success");
        } else {
            native.showToast?.(`Upload successful: ${out}`, "success");
        }
    } catch {
        native.showToast?.("FileUpload: network error while uploading URL", "critical");
    }
}

function updateUiLabels(): void {
    const svc = getServiceLabel();
    ui.chatButtons.update("file-upload", {
        service: settings.store.serviceType,
        tooltip: `FileUpload — Upload to ${svc}`,
    });
    ui.contextMenus.update("message", "file-upload", { label: `Upload to ${svc}` });
    ui.contextMenus.update("image-context", "file-upload", { label: `Upload to ${svc}` });
}

const settings = definePluginSettings({
    serviceType: {
        type: OptionType.SELECT,
        description: "Selected uploader service",
        options: SERVICE_OPTIONS,
        hidden: true,
        onChange: updateUiLabels,
    },
    serviceUrl: { type: OptionType.STRING, description: "Zipline service URL", default: "", hidden: true },
    ziplineToken: { type: OptionType.STRING, description: "Zipline auth token", default: "", hidden: true },
    ziplineStripExtension: { type: OptionType.BOOLEAN, description: "Strip file extension", default: false, hidden: true },
    ziplineOriginalName: { type: OptionType.BOOLEAN, description: "Keep original file name", default: false, hidden: true },
    folderId: { type: OptionType.STRING, description: "Optional Zipline folder ID", default: "", hidden: true },
    ezHostKey: { type: OptionType.STRING, description: "E-Z Host API key", default: "", hidden: true },
    nestToken: { type: OptionType.STRING, description: "Nest API token", default: "", hidden: true },
    encryptingHostKey: { type: OptionType.STRING, description: "Encrypting.host API key", default: "", hidden: true },
    encryptingHostUrlStyle: {
        type: OptionType.SELECT,
        description: "Encrypting.host URL style",
        default: "query",
        options: [
            { label: "Query", value: "query", default: true },
            { label: "Param", value: "param" },
            { label: "Fake Link", value: "fakelink" },
            { label: "Embed", value: "embed" },
        ],
        hidden: true,
    },
    encryptingHostDomains: { type: OptionType.STRING, description: "Encrypting.host domains JSON list", default: '["offensive"]', hidden: true },
    encryptingHostTitle: { type: OptionType.STRING, description: "Optional Encrypting.host embed title", default: "", hidden: true },
    encryptingHostColor: { type: OptionType.STRING, description: "Optional Encrypting.host embed color", default: "", hidden: true },
    encryptingHostFakelink: { type: OptionType.STRING, description: "Optional Encrypting.host fake link", default: "", hidden: true },
    s3Endpoint: { type: OptionType.STRING, description: "S3-compatible endpoint URL", default: "", hidden: true },
    s3Bucket: { type: OptionType.STRING, description: "S3 bucket name", default: "", hidden: true },
    s3Region: { type: OptionType.STRING, description: "S3 region (use auto for R2)", default: "auto", hidden: true },
    s3AccessKeyId: { type: OptionType.STRING, description: "S3 access key ID", default: "", hidden: true },
    s3SecretAccessKey: { type: OptionType.STRING, description: "S3 secret access key", default: "", hidden: true },
    s3SessionToken: { type: OptionType.STRING, description: "Optional S3 session token", default: "", hidden: true },
    s3PublicUrl: { type: OptionType.STRING, description: "Optional public base URL", default: "", hidden: true },
    s3Prefix: { type: OptionType.STRING, description: "Optional S3 object key prefix", default: "", hidden: true },
    s3ForcePathStyle: { type: OptionType.BOOLEAN, description: "Use path-style S3 URLs", default: true, hidden: true },
    litterboxExpiry: {
        type: OptionType.SELECT,
        description: "Litterbox retention window",
        default: "24h",
        options: [
            { label: "1 hour", value: "1h" },
            { label: "12 hours", value: "12h" },
            { label: "24 hours", value: "24h", default: true },
            { label: "72 hours", value: "72h" },
        ],
        hidden: true,
    },
    catboxUserhash: { type: OptionType.STRING, description: "Catbox userhash for account binding", default: "", hidden: true },
    sharexConfig: { type: OptionType.STRING, description: "ShareX custom uploader JSON", default: "", hidden: true },
    disableFallbacks: { type: OptionType.BOOLEAN, description: "Disable fallback upload services", default: false, hidden: true },
    autoSend: { type: OptionType.BOOLEAN, description: "Insert uploaded URL in chat input", default: false, hidden: true },
    autoFormat: { type: OptionType.BOOLEAN, description: "Wrap inserted URL in angle brackets", default: false, hidden: true },
    bypassDiscordUpload: { type: OptionType.BOOLEAN, description: "Bypass Discord uploads and use FileUpload instead.", default: true, hidden: true },
    bypassDiscordUploadOnlyOverLimit: { type: OptionType.BOOLEAN, description: "Only use FileUpload if the file(s) exceed the file size limit.", default: true, hidden: true },
    customDiscordFileSizeLimitMB: { type: OptionType.NUMBER, description: "Manual Discord file size limit in MB. 0 means automatic detection.", default: 0, hidden: true },
    gofileToken: { type: OptionType.STRING, description: "Optional GoFile API token", default: "", hidden: true },
    fallbackOrder: { type: OptionType.STRING, description: "Fallback uploader order", default: DEFAULT_FALLBACK_ORDER, hidden: true },
    pixelVaultKey: { type: OptionType.STRING, description: "PixelVault upload key", default: "", hidden: true },
    pixelDrainKey: { type: OptionType.STRING, description: "Optional PixelDrain API key", default: "", hidden: true },
    uploadTimeoutMs: { type: OptionType.NUMBER, description: "Upload timeout in milliseconds", default: 300000, hidden: true },
    stripQueryParams: { type: OptionType.BOOLEAN, description: "Strip query params from uploaded URLs", default: false, hidden: true },
    embedProxyEnabled: { type: OptionType.BOOLEAN, description: "Proxy uploaded video links through an embed helper service.", default: false, hidden: true },
    embedProxyService: {
        type: OptionType.SELECT,
        description: "Embed helper service to wrap uploaded video links.",
        default: "nfp",
        options: [
            { label: "CORS Proxy", value: "cors" },
            { label: "discord.nfp.is", value: "nfp", default: true },
        ],
        hidden: true,
    },
    corsProxyUrl: { type: OptionType.STRING, description: "Optional CORS proxy URL used for browser uploads", default: "", hidden: true },
    apngToGif: { type: OptionType.BOOLEAN, description: "Convert APNG uploads to GIF", default: false, hidden: true },
    preserveOriginalFilename: { type: OptionType.BOOLEAN, description: "Preserve the original filename when uploading.", default: true, hidden: true },
    autoCopy: { type: OptionType.BOOLEAN, description: "Auto copy upload URL", default: true, hidden: true },
    autoUploadPastedFiles: { type: OptionType.BOOLEAN, description: "Automatically upload files from clipboard to image host when pasting in chat input.", default: false },
    webdavUrl: { type: OptionType.STRING, description: "WebDAV server URL", default: "", hidden: true },
    webdavUsername: { type: OptionType.STRING, description: "WebDAV username", default: "", hidden: true },
    webdavPassword: { type: OptionType.STRING, description: "WebDAV password or app token", default: "", hidden: true },
    webdavDirectory: { type: OptionType.STRING, description: "Optional subdirectory on the WebDAV server", default: "", hidden: true },
    webdavServerType: {
        type: OptionType.SELECT,
        description: "WebDAV server type",
        default: "nextcloud",
        options: [
            { label: "Nextcloud", value: "nextcloud", default: true },
            { label: "ownCloud", value: "owncloud" },
            { label: "Generic WebDAV", value: "generic" },
        ],
        hidden: true,
    },
    webdavShareType: {
        type: OptionType.SELECT,
        description: "WebDAV share link format",
        default: "share-page",
        options: [
            { label: "Share Page", value: "share-page", default: true },
            { label: "Direct Download", value: "direct-download" },
            { label: "Markdown Link", value: "markdown" },
        ],
        hidden: true,
    },
    uploadAllowedFileTypes: { type: OptionType.STRING, description: "Comma-separated list of allowed file extensions (e.g. png,jpg,gif,mp4). Leave empty to allow all files.", default: "", hidden: true },
    settingsComponent: {
        type: OptionType.COMPONENT,
        description: "Settings",
        render(): Equicord.UiNode {
            const svc = String(settings.store.serviceType || "zipline");
            const serviceNodes: Equicord.UiNode[] = [];
            if (svc === "zipline") {
                serviceNodes.push(
                    { type: "input", id: "fu-url", value: String(settings.store.serviceUrl || ""), placeholder: "https://your-zipline-instance.com", action: "set-url" },
                    { type: "input", id: "fu-zipline-token", value: String(settings.store.ziplineToken || ""), placeholder: "Zipline API token", action: "set-zipline-token" },
                );
            } else if (svc === "catbox") {
                serviceNodes.push(
                    { type: "input", id: "fu-catbox-hash", value: String(settings.store.catboxUserhash || ""), placeholder: "Optional Catbox userhash", action: "set-catbox-hash" },
                );
            } else if (svc === "litterbox") {
                serviceNodes.push({
                    type: "select",
                    id: "fu-litterbox-expiry",
                    value: String(settings.store.litterboxExpiry || "24h"),
                    options: [
                        { label: "1 hour", value: "1h" },
                        { label: "12 hours", value: "12h" },
                        { label: "24 hours", value: "24h" },
                        { label: "72 hours", value: "72h" },
                    ],
                    action: "set-litterbox-expiry",
                });
            } else if (svc === "nest") {
                serviceNodes.push({ type: "input", id: "fu-nest-token", value: String(settings.store.nestToken || ""), placeholder: "Nest API token", action: "set-nest-token" });
            } else if (svc === "s3") {
                serviceNodes.push(
                    { type: "input", id: "fu-s3-endpoint", value: String(settings.store.s3Endpoint || ""), placeholder: "S3 Endpoint URL", action: "set-s3-endpoint" },
                    { type: "input", id: "fu-s3-bucket", value: String(settings.store.s3Bucket || ""), placeholder: "S3 Bucket", action: "set-s3-bucket" },
                );
            } else if (svc === "webdav") {
                serviceNodes.push(
                    { type: "input", id: "fu-webdav-url", value: String(settings.store.webdavUrl || ""), placeholder: "WebDAV Server URL", action: "set-webdav-url" },
                );
            }

            return {
                type: "stack",
                gap: 8,
                children: [
                    {
                        type: "select",
                        id: "fu-service",
                        value: svc,
                        options: SERVICE_OPTIONS.map(o => ({ label: o.label, value: o.value })),
                        action: "set-service",
                    },
                    ...serviceNodes,
                    { type: "switch", id: "fu-auto-copy", label: "Auto Copy URL", value: Boolean(settings.store.autoCopy), action: "toggle-auto-copy" },
                    { type: "switch", id: "fu-auto-format", label: "Format Inserted URL", value: Boolean(settings.store.autoFormat), action: "toggle-auto-format" },
                    { type: "switch", id: "fu-strip-query", label: "Strip Query Parameters", value: Boolean(settings.store.stripQueryParams), action: "toggle-strip-query" },
                    { type: "switch", id: "fu-embed-proxy", label: "Use Embed Proxy", value: Boolean(settings.store.embedProxyEnabled), action: "toggle-embed-proxy" },
                    { type: "switch", id: "fu-bypass", label: "Bypass Discord Upload Button", value: Boolean(settings.store.bypassDiscordUpload), action: "toggle-bypass" },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-service" && value) {
                settings.store.serviceType = value as any;
                updateUiLabels();
            } else if (action === "set-url" && typeof value === "string") settings.store.serviceUrl = value.trim();
            else if (action === "set-zipline-token" && typeof value === "string") settings.store.ziplineToken = value.trim();
            else if (action === "set-catbox-hash" && typeof value === "string") settings.store.catboxUserhash = value.trim();
            else if (action === "set-litterbox-expiry" && value) settings.store.litterboxExpiry = value as any;
            else if (action === "set-nest-token" && typeof value === "string") settings.store.nestToken = value.trim();
            else if (action === "set-s3-endpoint" && typeof value === "string") settings.store.s3Endpoint = value.trim();
            else if (action === "set-s3-bucket" && typeof value === "string") settings.store.s3Bucket = value.trim();
            else if (action === "set-webdav-url" && typeof value === "string") settings.store.webdavUrl = value.trim();
            else if (action === "toggle-auto-copy") settings.store.autoCopy = !settings.store.autoCopy;
            else if (action === "toggle-auto-format") settings.store.autoFormat = !settings.store.autoFormat;
            else if (action === "toggle-strip-query") settings.store.stripQueryParams = !settings.store.stripQueryParams;
            else if (action === "toggle-embed-proxy") settings.store.embedProxyEnabled = !settings.store.embedProxyEnabled;
            else if (action === "toggle-bypass") settings.store.bypassDiscordUpload = !settings.store.bypassDiscordUpload;
        },
    },
});

const cleanups: (() => void)[] = [];

async function handleContextUpload(event: Equicord.UiClickEvent): Promise<void> {
    if (event.value && /^https:\/\/\S+$/i.test(event.value.trim())) {
        await uploadRemoteUrl(event.value.trim());
        return;
    }
    const msg = await getContextMessage(event);
    const url = msg?.attachments?.[0]?.url
        ?? msg?.embeds?.[0]?.image?.url
        ?? msg?.embeds?.[0]?.video?.url
        ?? msg?.embeds?.[0]?.thumbnail?.url;
    if (typeof url === "string" && /^https:\/\/\S+$/i.test(url)) {
        await uploadRemoteUrl(url);
        return;
    }
    native.showToast?.("FileUpload: no media URL found in context.", "warning");
}

function handleChatButtonClick(): void {
    const clip = (native.readClipboard?.() || "").trim();
    const isUrl = /^https:\/\/\S+$/i.test(clip);
    const serviceLabel = getServiceLabel();

    if (isUrl) {
        const hostNote = settings.store.serviceType === "litterbox" ? `Litterbox (${settings.store.litterboxExpiry})` : "Catbox";
        ui.modals.confirm({
            title: "FileUpload — Re-host Clipboard URL",
            body: `Upload this URL via ${hostNote}?\n\n${clip}\n\nSelected service: ${serviceLabel}${settings.store.serviceUrl ? ` (${settings.store.serviceUrl})` : ""}`,
            confirmText: "Upload URL",
            onConfirm() {
                void uploadRemoteUrl(clip);
            },
        });
        return;
    }

    const summary = [
        `Service: ${serviceLabel}`,
        `Endpoint: ${settings.store.serviceUrl || "(default)"}`,
        `Bypass Discord Upload: ${settings.store.bypassDiscordUpload ? "ON" : "OFF"}`,
        `Auto-Copy URL: ${settings.store.autoCopy ? "ON" : "OFF"}`,
        `Strip Query Params: ${settings.store.stripQueryParams ? "ON" : "OFF"}`,
        `Embed Proxy: ${settings.store.embedProxyEnabled ? settings.store.embedProxyService : "OFF"}`,
        `Fallbacks: ${settings.store.disableFallbacks ? "disabled" : settings.store.fallbackOrder}`,
        "",
        "Tip: copy an https:// file URL to your clipboard and click FileUpload again to re-host it.",
    ].join("\n");
    ui.modals.confirm({
        title: "FileUpload Configuration",
        body: summary,
        confirmText: settings.store.bypassDiscordUpload ? "Disable Bypass" : "Enable Bypass",
        onConfirm() {
            settings.store.bypassDiscordUpload = !settings.store.bypassDiscordUpload;
            native.showToast?.(
                `FileUpload: Discord upload bypass ${settings.store.bypassDiscordUpload ? "enabled" : "disabled"}`,
                "info",
            );
        },
    });
}

definePlugin({
    name: "FileUpload",
    description: "Upload files to hosting services like Zipline, Nest, S3, and WebDAV",
    tags: ["Media"],
    authors: [
        { name: "creations", id: "209830981060788225" },
        { name: "Key", id: "1230319937155760131" },
        { name: "ScattrdBlade", id: "678007540608532491" },
    ],
    settings,

    start() {
        const svc = getServiceLabel();
        cleanups.push(
            ui.chatButtons.add("file-upload", {
                icon: "icons/Upload.svg",
                label: "FileUpload",
                tooltip: `FileUpload — Upload to ${svc}`,
                service: settings.store.serviceType,
                onClick: handleChatButtonClick,
            }),
            ui.contextMenus.add("message", {
                icon: "icons/Upload.svg",
                id: "file-upload",
                label: `Upload to ${svc}`,
                onClick: handleContextUpload,
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/Upload.svg",
                id: "file-upload",
                label: `Upload to ${svc}`,
                onClick: handleContextUpload,
            }),
            ui.contextMenus.add("channel-attach", {
                icon: "icons/LinkExternalSmall.svg",
                id: "file-upload-manual",
                label: "Upload to Host",
                onClick: handleChatButtonClick,
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "uploadstatus",
            description: "Show current FileUpload host configuration",
            execute(ctx) {
                messages.sendBotMessage(
                    ctx.channelId,
                    `FileUpload service: ${settings.store.serviceType} (${getServiceLabel()}) | URL: ${settings.store.serviceUrl || "(default)"} | autoCopy=${settings.store.autoCopy}`,
                );
                return { cancel: true };
            },
        },
    ],
});
