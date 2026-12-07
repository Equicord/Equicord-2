const { OptionType, RestAPI, definePlugin, definePluginSettings, native } = equicord;

const remoteAuth = "/users/@me/remote-auth";
let link = "";
let active = false;
let pending = false;
let generation = 0;
let handshake: string | undefined;
let expiry: number | undefined;

function cancelSession() {
    generation++;
    pending = false;
    clearTimeout(expiry);
    const token = handshake;
    handshake = undefined;
    if (token) cancelHandshake(token);
}

function cancelHandshake(token: string) {
    void RestAPI.post({
        url: `${remoteAuth}/cancel`,
        body: { handshake_token: token },
    }).catch(() => {});
}

async function beginSession(input: string) {
    if (!active || pending) return;
    const fingerprint = /^https:\/\/discord\.com\/ra\/([\w-]+)$/.exec(input.trim())?.[1];
    if (!fingerprint) {
        native.showToast?.("Paste a login QR link from discord.com.", "warning");
        return;
    }

    cancelSession();
    const request = generation;
    pending = true;
    link = "";
    try {
        const reply = await RestAPI.post<{ handshake_token?: string }>({
            url: remoteAuth,
            body: { fingerprint },
        });
        const token = reply.body?.handshake_token;
        if (!token) throw new Error("Missing remote authentication handshake");
        if (!active || generation !== request) {
            cancelHandshake(token);
            return;
        }
        handshake = token;
        expiry = setTimeout(cancelSession, 30_000);
    } catch {
        if (active && generation === request) native.showToast?.("Could not start Discord QR login. Generate a fresh QR code and try again.", "warning");
    } finally {
        if (generation === request) pending = false;
    }
}

async function approveSession() {
    if (!active || pending || !handshake) return;
    const token = handshake;
    handshake = undefined;
    clearTimeout(expiry);
    pending = true;
    const request = generation;
    try {
        await RestAPI.post({
            url: `${remoteAuth}/finish`,
            body: { handshake_token: token },
        });
        if (active && generation === request) native.showToast?.("Discord QR login approved.", "success");
    } catch {
        cancelHandshake(token);
        if (active && generation === request) native.showToast?.("Discord QR login failed or expired.", "warning");
    } finally {
        if (generation === request) pending = false;
    }
}

const settings = definePluginSettings({
    scanQr: {
        type: OptionType.COMPONENT,
        description: "Approve a Discord login using the link decoded from a QR code.",
        render(): Equicord.UiNode {
            if (handshake) return {
                type: "stack",
                children: [
                    { type: "notice", icon: "icons/QrCode.svg", color: "warn", text: "Approve this login only if you opened Discord on a device you control. Approval gives that device access to your account." },
                    { type: "row", children: [
                        { type: "button", id: "qr-approve", label: "Approve login", action: "approve", variant: "danger" },
                        { type: "button", id: "qr-cancel", label: "Cancel", action: "cancel" },
                    ] },
                ],
            };
            return {
                type: "stack",
                children: [
                    { type: "input", id: "qr-link", value: link, placeholder: "https://discord.com/ra/…", action: "link" },
                    { type: "button", id: "qr-review", label: "Review QR login", action: "review", disabled: !active || pending },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "link") link = value ?? "";
            if (action === "review") void beginSession(link);
            if (action === "approve") void approveSession();
            if (action === "cancel") cancelSession();
        },
    },
});

definePlugin({
    name: "LoginWithQR",
    description: "Approve a Discord login on another device using its login QR link.",
    tags: ["Utility"],
    authors: [{ name: "Nexpid", id: "853550207039832084" }],
    settings,
    start() { active = true; },
    stop() {
        active = false;
        link = "";
        cancelSession();
    },
});
