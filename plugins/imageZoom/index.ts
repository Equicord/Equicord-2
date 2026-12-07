const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const cleanups: Array<() => void> = [];
let running = false;

function refreshMenuLabels() {
    if (!running) return;
    ui.contextMenus.update("image-context", "vc-square", {
        label: `Square Lens (${settings.store.square ? "On" : "Off"})`,
    });
    ui.contextMenus.update("image-context", "vc-nearest-neighbour", {
        label: `Nearest Neighbour (${settings.store.nearestNeighbour ? "On" : "Off"})`,
    });
}

const settings = definePluginSettings({
    saveZoomValues: { type: OptionType.BOOLEAN, description: "Whether to save zoom and lens size values", default: true },
    invertScroll: { type: OptionType.BOOLEAN, description: "Invert scroll", default: true },
    nearestNeighbour: {
        type: OptionType.BOOLEAN,
        description: "Use Nearest Neighbour Interpolation when scaling images",
        default: false,
        onChange: refreshMenuLabels,
    },
    square: {
        type: OptionType.BOOLEAN,
        description: "Make the lens square",
        default: false,
        onChange: refreshMenuLabels,
    },
    zoom: { description: "Zoom of the lens", type: OptionType.SLIDER, markers: [1, 5, 10, 20, 30, 40, 50], default: 2 },
    size: { description: "Radius / Size of the lens", type: OptionType.SLIDER, markers: [50, 100, 250, 500, 750, 1000], default: 100 },
    zoomSpeed: { description: "How fast the zoom / lens size changes", type: OptionType.SLIDER, markers: [0.1, 0.5, 1, 2, 3, 4, 5], default: 0.5 },
});

definePlugin({
    name: "ImageZoom",
    description: "Lets you zoom in to images and gifs. Use scroll wheel to zoom in and shift + scroll wheel to increase lens radius / size",
    tags: ["Media", "Utility"],
    authors: [{ name: "Syncxv", id: "549244932213309442" }],
    settings,

    start() {
        running = true;
        cleanups.push(
            ui.contextMenus.add("image-context", {
                icon: "icons/GridSquare.svg",
                id: "vc-square",
                label: `Square Lens (${settings.store.square ? "On" : "Off"})`,
                onClick() {
                    settings.store.square = !settings.store.square;
                    refreshMenuLabels();
                    native.showToast?.(`ImageZoom: Square Lens ${settings.store.square ? "enabled" : "disabled"}`, "info");
                },
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/ImageSparkle.svg",
                id: "vc-nearest-neighbour",
                label: `Nearest Neighbour (${settings.store.nearestNeighbour ? "On" : "Off"})`,
                onClick() {
                    settings.store.nearestNeighbour = !settings.store.nearestNeighbour;
                    refreshMenuLabels();
                    native.showToast?.(`ImageZoom: Nearest Neighbour ${settings.store.nearestNeighbour ? "enabled" : "disabled"}`, "info");
                },
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/MagnifyingGlassPlus.svg",
                id: "vc-image-zoom-settings",
                label: "ImageZoom Settings",
                onClick() {
                    const body = [
                        `Zoom: ${settings.store.zoom}x (speed: ${settings.store.zoomSpeed}x)`,
                        `Lens Size: ${settings.store.size}px (${settings.store.square ? "square" : "circle"})`,
                        `Interpolation: ${settings.store.nearestNeighbour ? "Nearest Neighbour" : "Smooth"}`,
                        `Invert Scroll: ${settings.store.invertScroll ? "ON" : "OFF"} | Save Values: ${settings.store.saveZoomValues ? "ON" : "OFF"}`,
                    ].join("\n");
                    ui.modals.confirm({
                        title: "ImageZoom Settings",
                        body,
                        confirmText: "Reset Zoom Defaults",
                        onConfirm() {
                            settings.store.zoom = 2;
                            settings.store.size = 100;
                            settings.store.zoomSpeed = 0.5;
                            settings.store.square = false;
                            settings.store.nearestNeighbour = false;
                            refreshMenuLabels();
                            native.showToast?.("ImageZoom: reset zoom and lens settings to defaults", "success");
                        },
                    });
                },
            }),
        );
    },

    stop() {
        running = false;
        for (const off of cleanups.splice(0)) off();
    },
});
