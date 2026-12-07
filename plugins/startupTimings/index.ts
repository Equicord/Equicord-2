const { definePlugin, ui } = equicord;

let startedAt = 0;
let readyAt = 0;
let identifiedAt = 0;
let supplementalAt = 0;

definePlugin({
    name: "StartupTimings",
    description: "Adds Startup Timings to the Settings menu",
    tags: ["Developers"],
    authors: [{ name: "Megumin", id: "545581357812678656" }],

    start() {
        startedAt = Date.now();
    },

    stop() {
        startedAt = 0;
        readyAt = 0;
        identifiedAt = 0;
        supplementalAt = 0;
    },

    gatewaySend: {
        IDENTIFY() {
            if (!identifiedAt) identifiedAt = Date.now();
        },
    },
    gateway: {
        READY() {
            if (!readyAt) readyAt = Date.now();
        },
        READY_SUPPLEMENTAL() {
            if (!supplementalAt) supplementalAt = Date.now();
        },
    },

    commands: [
        {
            name: "timings",
            description: "Show Equicord startup and gateway READY timings",
            execute() {
                const delta = (at: number) => at && startedAt ? `${at - startedAt} ms` : "not observed";
                ui.modals.alert("Gateway startup timings", [
                    `Gateway IDENTIFY: ${delta(identifiedAt)}`,
                    `Gateway READY: ${delta(readyAt)}`,
                    `Gateway READY_SUPPLEMENTAL: ${delta(supplementalAt)}`,
                    "",
                    "See Startup Timings in Equicord settings for Phoenix’s native trace.",
                ].join("\n"));
                return { cancel: true };
            },
        },
    ],
});
