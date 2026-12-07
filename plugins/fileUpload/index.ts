const { OptionType, definePlugin, definePluginSettings, ui, messages, native } = equicord;

const settings = definePluginSettings({
    serviceType: {
        type: OptionType.SELECT,
        description: "Selected uploader service",
        options: [
            { label: "Zipline", value: "zipline", default: true },
            { label: "Nest", value: "nest" },
            { label: "E-Z Host", value: "ezhost" },
            { label: "Catbox", value: "catbox" },
            { label: "Litterbox", value: "litterbox" },
            { label: "S3", value: "s3" },
            { label: "WebDAV", value: "webdav" },
        ],
        hidden: true,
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
        options: [
            { label: "Query", value: "query", default: true },
            { label: "Subdomain", value: "subdomain" },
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
    fallbackOrder: { type: OptionType.STRING, description: "Fallback uploader order", default: "catbox,litterbox,gofile", hidden: true },
    pixelVaultKey: { type: OptionType.STRING, description: "PixelVault upload key", default: "", hidden: true },
    pixelDrainKey: { type: OptionType.STRING, description: "Optional PixelDrain API key", default: "", hidden: true },
    uploadTimeoutMs: { type: OptionType.NUMBER, description: "Upload timeout in milliseconds", default: 300000, hidden: true },
    stripQueryParams: { type: OptionType.BOOLEAN, description: "Strip query params from uploaded URLs", default: false, hidden: true },
    embedProxyEnabled: { type: OptionType.BOOLEAN, description: "Proxy uploaded video links through an embed helper service.", default: false, hidden: true },
    embedProxyService: {
        type: OptionType.SELECT,
        description: "Embed helper service to wrap uploaded video links.",
        options: [
            { label: "NFP", value: "nfp", default: true },
            { label: "Custom", value: "custom" },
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
        options: [
            { label: "Nextcloud", value: "nextcloud", default: true },
            { label: "OwnCloud", value: "owncloud" },
            { label: "Generic", value: "generic" },
        ],
        hidden: true,
    },
    webdavShareType: {
        type: OptionType.SELECT,
        description: "WebDAV share link format",
        options: [
            { label: "Share Page", value: "share-page", default: true },
            { label: "Direct Download", value: "direct" },
        ],
        hidden: true,
    },
    uploadAllowedFileTypes: { type: OptionType.STRING, description: "Comma-separated list of allowed file extensions (e.g. png,jpg,gif,mp4). Leave empty to allow all files.", default: "", hidden: true },
    settingsComponent: {
        type: OptionType.COMPONENT,
        description: "Settings",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    {
                        type: "select",
                        id: "fu-service",
                        value: String(settings.store.serviceType || "zipline"),
                        options: [
                            { label: "Zipline", value: "zipline" },
                            { label: "Nest", value: "nest" },
                            { label: "Catbox", value: "catbox" },
                            { label: "Litterbox", value: "litterbox" },
                            { label: "S3", value: "s3" },
                        ],
                        action: "set-service",
                    },
                    {
                        type: "input",
                        id: "fu-url",
                        value: String(settings.store.serviceUrl || ""),
                        placeholder: "https://your-zipline-host.example/api/upload",
                        action: "set-url",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-service" && value) settings.store.serviceType = value as any;
            else if (action === "set-url" && typeof value === "string") settings.store.serviceUrl = value.trim();
        },
    },
});

let removeBtn: (() => void) | null = null;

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
        removeBtn = ui.chatButtons.add("file-upload", {
            icon: "icons/Upload.svg",
            label: "FileUpload",
            service: settings.store.serviceType,
            onClick() {
                const clip = (native.readClipboard?.() || "").trim();
                const isUrl = /^https:\/\/\S+$/i.test(clip);
                if (isUrl) {
                    ui.modals.confirm({
                        title: "FileUpload — Re-host Clipboard URL",
                        body: `Upload this URL via Catbox?\n\n${clip}\n\nActive host setting: ${settings.store.serviceType}${settings.store.serviceUrl ? ` (${settings.store.serviceUrl})` : ""}`,
                        confirmText: "Upload URL",
                        onConfirm() {
                            const params = new URLSearchParams({ reqtype: "urlupload", url: clip });
                            if (settings.store.catboxUserhash) params.set("userhash", settings.store.catboxUserhash);
                            void fetch("https://catbox.moe/user/api.php", {
                                method: "POST",
                                headers: { "Content-Type": "application/x-www-form-urlencoded" },
                                body: params.toString(),
                            })
                                .then(r => r.text())
                                .then(resUrl => {
                                    const cleaned = resUrl.trim();
                                    if (!cleaned.startsWith("https://")) {
                                        native.showToast?.(`FileUpload: upload failed (${cleaned.slice(0, 80)})`, "danger");
                                        return;
                                    }
                                    const out = settings.store.autoFormat ? `<${cleaned}>` : cleaned;
                                    if (settings.store.autoCopy) native.copyToClipboard?.(out);
                                    native.showToast?.(`FileUpload: uploaded ${out}`, "success");
                                })
                                .catch(() => {
                                    native.showToast?.("FileUpload: network error while uploading URL", "danger");
                                });
                        },
                    });
                    return;
                }
                const summary = [
                    `Service: ${settings.store.serviceType}`,
                    `Endpoint: ${settings.store.serviceUrl || "(default)"}`,
                    `Bypass Discord Upload: ${settings.store.bypassDiscordUpload ? "ON" : "OFF"}`,
                    `Auto-Copy URL: ${settings.store.autoCopy ? "ON" : "OFF"}`,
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
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },

    commands: [
        {
            name: "uploadstatus",
            description: "Show current FileUpload host configuration",
            execute(ctx) {
                messages.sendBotMessage(
                    ctx.channelId,
                    `FileUpload service: ${settings.store.serviceType} | URL: ${settings.store.serviceUrl || "(default)"} | autoCopy=${settings.store.autoCopy}`,
                );
                return { cancel: true };
            },
        },
    ],
});
