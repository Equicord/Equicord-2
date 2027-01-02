declare namespace Equicord {
    interface OverlayItem {
        x: number;
        y: number;
        size: number;
        opacity?: number;
        color?: string;
        text?: string;
        icon?: string;
        round?: boolean;
        sprite?: { url: string; columns: number; rows: number; column: number; row: number };
    }

    interface GuildNotificationSettings {
        /** Includes the current expiration state of timed server mutes. */
        readonly muted?: boolean;
        /** Effective level from the user override or guild default. 0 is all messages, 1 mentions and 2 nothing. */
        readonly messageNotifications?: 0 | 1 | 2;
        readonly suppressEveryone?: boolean;
        readonly suppressRoles?: boolean;
    }

    interface ChannelReadState {
        readonly unread?: boolean;
        readonly mentionCount?: number;
        /** Phoenix's live count for the current acknowledgement in a mounted conversation. */
        readonly mountedUnread?: { readonly count: number; readonly estimated: boolean };
    }

    type ChannelAck = {
        channel_id: string;
        message_id: string;
        /** Null outside a server. */
        guild_id: string | null;
    };

    type FrecencySettings = {
        guildAndChannelFrecency: { guildAndChannels: Record<string, { totalUses: number; }>; };
        favoriteEmojis: { emojis: string[]; };
        emojiFrecency?: { emojis: Record<string, { totalUses: number; }>; };
        emojiReactionFrecency?: { emojis: Record<string, { totalUses: number; }>; };
        guildAndChannelFrecency?: { guildAndChannels: Record<string, { totalUses: number; }>; };
        favoriteGifs: {
            gifs: Record<string, { format: number; src: string; width: number; height: number; order: number; }>;
            hideTooltip: boolean;
        };
    };

    interface Manifest {
        name: string;
        description: string;
        version?: string;
        authors: { name: string; id?: string; }[];
        tags?: string[];
        searchTerms?: string[];
        enabledByDefault?: boolean;
        requiresRestart?: boolean;
        required?: boolean;
        isVencord?: boolean;
        isModified?: boolean;
        /** Read at build time and applied by Rust before Phoenix runs, so they can't be computed at runtime. */
        patches?: Patch[];
    }

    type Patch = MatchPatch | SkipPatch;

    interface MatchPatch {
        /** A string Phoenix uses. Only matches inside the function that loads it, or pointing at that function, count. */
        find?: string;
        /** Hex bytes with ?? for any byte. Needs four fixed bytes in a row and must match exactly once. Skipped on a platform without a pattern. */
        match: { windows?: string; linux?: string; };
        /** Hex bytes written over the start of the match, put back when the plugin is disabled. */
        replace: string;
    }

    /** Keeps Phoenix from loading the address of the function that uses `find`: the last
     * conditional branch before that load is removed or made unconditional. One site only. */
    interface SkipPatch {
        find: string;
        skip: "load";
        /** Reject the skip if the same function also uses this string. */
        keep?: string;
    }

    interface User {
        id: string;
        username: string;
        globalName: string | null;
        /** Avatar hash for cdn.discordapp.com/avatars/<id>/<hash>.png, null for the default avatar. */
        avatar: string | null;
    }

    type Json = string | number | boolean | null | Json[] | { [key: string]: Json; };

    interface OptionBase<T> {
        description?: string;
        /** Shown in place of the key, which is otherwise split at its capitals. */
        displayName?: string;
        /** Start a titled group of consecutive plugin settings. */
        section?: string;
        placeholder?: string;
        restartNeeded?: boolean;
        /** A function is asked again each time the settings are drawn. */
        hidden?: boolean | ((this: { readonly store: any; }) => boolean);
        disabled?: boolean | ((this: { readonly store: any; }) => boolean);
        onChange?(value: T): void;
        /** Asked before a value the user entered is saved. A string is shown as the error. */
        isValid?(value: T): boolean | string;
    }

    interface StringOption extends OptionBase<string> {
        type: "string";
        default?: string;
        multiline?: boolean;
        componentProps?: { type?: "password"; };
    }

    interface NumberOption extends OptionBase<number> {
        type: "number";
        default?: number;
        min?: number;
        max?: number;
    }

    interface BigIntOption extends OptionBase<bigint> {
        type: "bigint";
        default?: string | bigint;
        min?: bigint;
        max?: bigint;
    }

    interface BooleanOption extends OptionBase<boolean> {
        type: "boolean";
        default?: boolean;
    }

    interface SelectOption<T extends string | number | boolean = string | number | boolean> extends OptionBase<T> {
        type: "select";
        options: readonly { label: string; value: T; default?: boolean; }[];
        default?: T;
    }

    interface SliderOption extends OptionBase<number> {
        type: "slider";
        markers: readonly number[];
        default?: number;
        /** If false, values between the markers can be picked too. */
        stickToMarkers?: boolean;
    }

    interface CustomOption<T = any> extends OptionBase<T> {
        type: "custom";
        default?: T;
    }

    interface UiBoxStyle {
        width?: number;
        height?: number;
        minWidth?: number;
        minHeight?: number;
        maxWidth?: number;
        maxHeight?: number;
        flexGrow?: number;
        flexShrink?: number;
        padding?: number;
        paddingX?: number;
        paddingY?: number;
        paddingLeft?: number;
        marginTop?: number;
        marginBottom?: number;
        marginLeft?: number;
        radius?: number;
        background?: string;
        activeBackground?: string;
        border?: boolean;
        borderTop?: boolean;
        borderRight?: boolean;
        borderBottom?: boolean;
        borderLeft?: boolean;
        borderColor?: string;
        overflowHidden?: boolean;
        active?: boolean;
        hover?: boolean;
        hoverBackground?: string;
        pressAction?: string;
        action?: string;
        contextAction?: string;
    }

    type UiNode =
        | { type: "profile_collection"; label: string; action: string; count: number; previews: { src?: string; userId?: string; text?: string; background?: string; icon?: string; }[]; }
        | (UiBoxStyle & { type: "stack"; tooltip?: string; headerAction?: { action: string; label: string; }; dragGrid?: boolean; dragAction?: string; gap?: number; align?: "start" | "center" | "end" | "stretch"; justify?: "start" | "between" | "center" | "end"; children: UiNode[]; })
        | (UiBoxStyle & { type: "row"; hoverColor?: string; animateAvatarOnHover?: boolean; avatarOverlap?: number; reactionKey?: string; burst?: boolean; /** Extension slots only. */ tooltip?: string; gap?: number; wrap?: boolean; align?: "start" | "center" | "end" | "stretch"; justify?: "start" | "between" | "around" | "center" | "end"; children: UiNode[]; })
        | { type: "scroll"; id?: string; gap?: number; height?: number; reservedHeight?: number; maxHeight?: number; width?: number; flexGrow?: number; padding?: number; paddingX?: number; paddingY?: number; children: UiNode[]; }
        | { type: "tabs"; items: readonly { id: string; label: string; }[]; active: string; action?: string; }
        | (UiBoxStyle & { type: "card"; gap?: number; padding?: number; bordered?: boolean; scrollWidth?: number; dragAction?: string; children: UiNode[]; })
        | { type: "divider"; vertical?: boolean; height?: number; }
        | { type: "heading"; title: string; description?: string; }
        | { type: "plugin_card"; name: string; isNew?: boolean; }
        | { type: "plugin_settings"; name: string; }
        | { type: "checkbox"; label: string; value: boolean; action: string; }
        | { type: "text"; text: string; tooltip?: string; size?: number; weight?: number; color?: "text" | "muted" | "danger" | "positive" | "brand" | "link" | "warn" | string; width?: number; flexGrow?: number; }
        | { type: "dot"; color?: string; size?: number; }
        | { type: "badge"; text: string; color?: string; bg?: string; }
        | { type: "user_mention"; userId: string; name?: string; }
        | { type: "avatar"; userId?: string; name?: string; src?: string; decorationSrc?: string; size?: number; fallbackColor?: string; }
        | { type: "perm_icon"; state: "allowed" | "denied"; }
        | { type: "info_icon"; id?: string; tooltip?: string; }
        /** `width` and `height` fit the image inside that box, `height` alone fills the width and crops. */
        | { type: "image"; thumbnail?: string; src: string; animated?: boolean; video?: boolean; pointer?: "drag" | "hover"; size?: number; width?: number; height?: number; radius?: number; tooltip?: string; }
        /** JSON uses the built-in highlighter. Windows x64 also accepts Phoenix syntax names.
         * Omit the language for plain text. Unsupported languages leave the source unchanged. */
        | { type: "code"; inline?: boolean; selectable?: boolean; text: string; size?: number; language?: string; }
        /** Chat Markdown with formatted timestamps, clickable HTTP(S) links and spoilers that reveal on click in custom modals.
         * Set `blocks: false` to format only timestamp tags or `revealSpoilers: true` to start with every spoiler visible. */
        | { type: "markdown"; highlight?: string; text: string; size?: number; weight?: number; color?: string; blocks?: boolean; revealSpoilers?: boolean; linkControls?: { id: string; show: string; hide: string } }
        | { type: "notice"; icon?: string; color?: "info" | "warn" | "danger"; text: string; }
        | { type: "input"; id: string; value: string; label?: string; placeholder?: string; sensitive?: boolean; multiline?: boolean; autoFocus?: boolean; action: string; }
        /** `onAction` gets the marker or the typed number as text. `stickToMarkers` defaults to true. */
        | { type: "slider"; id: string; value: number; markers: readonly number[]; stickToMarkers?: boolean; showMarkers?: boolean; disabled?: boolean; action: string; }
        /** A swatch next to a text input for the `#rrggbb` value. */
        | { type: "color"; id: string; value: string; placeholder?: string; action: string; }
        | { type: "select"; id: string; value: string; disabled?: boolean; grow?: boolean; options: readonly { label: string; value: string; }[]; action: string; }
        | { type: "switch"; id: string; label: string; description?: string; value: boolean; disabled?: boolean; action: string; }
        | { type: "icon"; icon: string; size?: number; color?: "default" | "brand" | "danger" | "positive" | "muted" | string; active?: boolean; hoverMessageId?: string; previewChannelId?: string; previewMessageId?: string; /** Not shown in settings. */ tooltip?: string; }
        /** Settings only. A click sends the icon path to `onAction`. */
        | { type: "icon_grid"; icons: readonly string[]; }
        | { type: "button"; id: string; label: string; tooltip?: string; icon?: string; colorValue?: string; image?: string; imageLight?: string; imageSize?: number; active?: boolean; color?: "default" | "brand" | "danger" | "positive" | "muted"; variant?: "primary" | "secondary" | "danger" | "danger_secondary" | "positive" | "critical-primary" | "critical-secondary"; size?: "small" | "medium"; disabled?: boolean; action: string; };

    interface CustomModalFooterButton {
        id?: string;
        label: string;
        variant?: "primary" | "secondary" | "danger" | "danger_secondary" | "positive" | "critical-primary" | "critical-secondary";
        icon?: string;
        disabled?: boolean;
        action: string;
    }

    interface CustomModalHandle {
        /** Replaces this modal’s in-memory preview and returns an image source valid until replacement or close. */
        previewPng(bytes: Uint8Array): string | null;
        previewGif(bytes: Uint8Array): string | null;
        readonly id: number;
        readonly native: boolean;
        update(next: { title?: string; size?: "sm" | "md" | "lg" | "xl"; body?: UiNode; footer?: CustomModalFooterButton[]; }): boolean;
        close(): boolean;
    }

    interface ContextMenuChildItem {
        type?: "separator";
        icon?: string;
        emojiId?: string;
        separator?: boolean;
        id?: string;
        label?: string;
        danger?: boolean;
        disabled?: boolean;
        checked?: boolean;
        radio?: boolean;
        requires?: "guild" | "channel" | "user" | "message" | "message-deleted" | "message-history" | "message-edits" | "message-diff";
        children?: readonly ContextMenuChildItem[];
        onClick?: (event: UiClickEvent) => void;
    }

    interface ImageFrame {
        width: number;
        height: number;
        data: Uint8Array;
        delay: number;
    }

    /** A round brush or eraser. Coordinates are in canvas pixels, with the first pixel centered at (0.5, 0.5). */
    type ImageStroke = {
        /** Stroke width in pixels, from 1 to 500. */
        width: number;
        /** Between 1 and 2048 points. Each coordinate must be between -8192 and 8192. */
        points: readonly { x: number; y: number }[];
    } & ({ color: number; erase?: false } | { erase: true; color?: never });

    /** What a context menu was opened on. */
    interface ContextMenuContext {
        pickerOwner?: string;
        gif?: {
            id: string;
            url?: string;
            src?: string;
            preview?: string;
            video?: string;
            thumbnail?: string;
            width?: number;
            height?: number;
        };
        /** Signed decimal ID of the folder whose native menu was opened. */
        folderId?: string;
        isSearchResult?: boolean;
        hasVoiceRecorder?: boolean;
        navId: string;
        selectedText?: string;
        folderId?: string;
        folderColor?: number;
        activityId?: string;
        /** The native game profile ID, independent of a user's presence. */
        gameId?: string;
        applicationId?: string;
        roleId?: string;
        emojiId?: string;
        /** Available when the picker supplies matching custom emoji markup. */
        emojiName?: string;
        emojiAnimated?: boolean;
        soundId?: string;
        stickerId?: string;
        attachmentId?: string;
        messageId?: string;
        channelId?: string;
        guildId?: string;
        userId?: string;
    }

    /** Rows with `canAddSubmenu` keep their native click when a patch sets `children`. */
    interface ContextMenuRow extends ContextMenuChildItem {
        readonly native?: number;
        readonly canAddSubmenu?: boolean;
        readonly accountLabel?: string;
    }

    /** The menu's rows in groups, a separator between each group. Push a group, or a row into a group, to add one. */
    type ContextMenuChildren = Array<ContextMenuRow[] | ContextMenuRow | null | undefined>;
    /** Runs once each time the menu opens, on the JS thread while Phoenix waits up to 100 ms. */
    type NavContextMenuPatchCallback = (children: ContextMenuChildren, context: ContextMenuContext) => void;
    type GlobalContextMenuPatchCallback = (navId: string, children: ContextMenuChildren, context: ContextMenuContext) => void;

    /** Merged over the row for one opening of the menu. */
    interface ContextMenuPatch {
        label?: string;
        icon?: string;
        danger?: boolean;
        checked?: boolean;
        radio?: boolean;
        children?: readonly ContextMenuChildItem[];
        onClick?: (event: UiClickEvent) => void;
    }

    interface ComponentOption<T = null> extends OptionBase<T> {
        type: "component";
        /** Makes the setting hold a value of this type in the store. */
        default?: T;
        render(): UiNode | null;
        onAction?(action: string, value?: string): void;
    }

    type Option = StringOption | NumberOption | BigIntOption | BooleanOption | SelectOption | SliderOption | CustomOption | ComponentOption<any>;
    type Options = Record<string, Option>;

    type OptionValue<O extends Option> =
        O extends StringOption ? string :
        O extends BigIntOption ? bigint :
        O extends NumberOption | SliderOption ? number :
        O extends BooleanOption ? boolean :
        O extends CustomOption<infer T> ? T :
        O extends { type: "component"; default: infer T; } ? T :
        O extends ComponentOption ? null :
        O extends { options: readonly { value: infer T; }[]; } ? T :
        never;

    interface Settings<D extends Options = Options, P extends object = {}> {
        readonly def: D;
        readonly store: { -readonly [K in keyof D]: OptionValue<D[K]>; } & P;
        readonly plain: { -readonly [K in keyof D]: OptionValue<D[K]>; } & P;
        readonly pluginName: string;
        withPrivateSettings<T extends object>(): Settings<D, T>;
    }

    /** Extra hidden, disabled or isValid for the settings that have them. */
    type SettingsChecks<D extends Options> = { [K in keyof D]?: Partial<Pick<OptionBase<any>, "hidden" | "disabled" | "isValid">>; };

    interface SettingsStore {
        readonly store: any;
        readonly plain: any;
        /** The plugin's own writes are heard at once, changes from elsewhere shortly after. */
        addChangeListener(path: string, callback: (value: any, path: string) => void): void;
        addPrefixChangeListener(path: string, callback: (value: any, path: string) => void): void;
        addGlobalChangeListener(callback: (root: any, path: string) => void): void;
        removeChangeListener(path: string, callback: (value: any, path: string) => void): void;
        removePrefixChangeListener(path: string, callback: (value: any, path: string) => void): void;
        removeGlobalChangeListener(callback: (root: any, path: string) => void): void;
        /** Calls this plugin's global listeners with the root and an empty path. */
        markAsChanged(): void;
    }

    type BackupType = "all" | "plugins" | "css" | "datastore";

    interface PluginInfo {
        readonly name: string;
        readonly description: string;
        readonly authors: readonly { readonly name: string; readonly id: string; }[];
        readonly tags: readonly string[];
        readonly searchTerms: readonly string[];
        readonly required: boolean;
        readonly enabledByDefault: boolean;
        readonly requiresRestart: boolean;
        readonly started: boolean;
    }

    /** Event data is the raw gateway payload, not Discord's Flux shape. */
    type Listener = (data: any, event: string) => void | Promise<void>;
    /** Return new data to replace it, false to drop the event, nothing to leave it alone. Answer at once: a promise is ignored. */
    type Interceptor = (data: any, event: string) => unknown;

    type ToolboxActions = Record<string,
        | (() => void)
        | { checked: boolean; action: () => void }
        | { choices: { id: string; label: string; checked: boolean; action: () => void }[] }
    >;

    interface Plugin extends Manifest {
        settings?: Settings<any>;
        /** Drawn under the description in the plugin's settings modal. */
        settingsTab?: "startupTimings" | {
            render(): UiNode;
            onAction?(action: string, value?: string): void;
        };
        settingsAboutComponent?(): UiNode | null;
        onAboutAction?(action: string, value?: string): void;
        start?(): void | Promise<void>;
        stop?(): void;
        /** Runs after Discord has handled the event. "*" matches every event.
         * "equicord:notification" is sent with a MessageNotification when Phoenix notifies about a message.
         * "equicord:keydown" and "equicord:keyup" are sent with a KeyEvent, "equicord:modifiers" with Modifiers.
         * "equicord:wheel" is sent with a WheelEvent when the mouse wheel or a touchpad scrolls in a Phoenix window.
         * "equicord:mouseup" is sent with a MouseEvent when a mouse button goes up in a Phoenix window, and
         * "equicord:auxclick" right after it for every button but the left one.
         * "equicord:streamer-mode" is sent with { enabled: boolean } when streamer mode turns on or off.
         * "equicord:speaking" is sent with { userId: string, speakingFlags: number } when someone in your call, you
         * included, starts or stops speaking.
         * "equicord:draft-change" is sent with { channelId: string, draft: string } when a chat input's text changes.
         * "equicord:message-edit" is sent with { channelId: string, messageId: string } when you start editing a message.
         * "equicord:edit-paste" is sent with { channelId: string, messageId: string, files?: { name: string, bytesBase64: string }[], error?: string }
         * when files are pasted while editing a message and AddAttachments is on.
         * "equicord:guild-hydrated" is sent with { guildId: string } after each guild or channel-list cache fill.
         * "equicord:channel-select" is sent with { channelId: string, guildId: string | null } when Phoenix opens a channel.
         * "equicord:messages-loaded" is sent with { channelId: string } when a page of a channel's history lands. */
        gateway?: Record<string, Listener>;
        /** Runs before Discord sees the event. Keep it fast, it holds the event for at most 100 ms. */
        gatewayBefore?: Record<string, Interceptor>;
        /** Outbound gateway observers keyed by opcode name/number (e.g. "PRESENCE_UPDATE", "VOICE_STATE_UPDATE", "IDENTIFY", "*"). */
        gatewaySend?: Record<string, (data: any, frame: OutboundGatewayFrame) => void>;
        /** Outbound gateway interceptors keyed by opcode name/number. Return modified data, false to drop, or void. */
        gatewaySendBefore?: Record<string, (data: any, frame: OutboundGatewayFrame) => any | false>;
        /** Runs before a message is sent. Change message.content to rewrite it, return { cancel: true } to stop it. */
        onBeforeMessageSend?(channelId: string, message: Equicord.OutgoingMessage, options: Equicord.SendMessageOptions, props: Equicord.SendMessageProps): void | Equicord.Cancel | Promise<void | Equicord.Cancel>;
        audioProcessor?: Equicord.AudioProcessor;
        /** Runs before a message edit is saved. Change message.content to rewrite it, return { cancel: true } to stop it. */
        onBeforeMessageEdit?(channelId: string, messageId: string, message: Equicord.EditedMessage): void | Equicord.Cancel | Promise<void | Equicord.Cancel>;
        /** Runs on a left click on a message row. */
        onMessageClick?(message: Record<string, any>, channel: Record<string, any>, event: Equicord.MessageClickEvent): void;
        /** Renders an accessory for each message. Return null to skip that message. */
        renderMessageAccessory?: Equicord.MessageAccessoryFactory;
        /** Renders a decoration above each message. Return null to skip that message. */
        renderMessageDecoration?: Equicord.MessageDecorationFactory;
        /** Adds a button to the hover bar of each message. render returns null to skip that message. */
        messagePopoverButton?: { render: Equicord.MessagePopoverButtonFactory; icon?: string; requiresMessage?: boolean };
        /** Labelled quick actions shown in Equicord Toolbox. A function is called again each time the toolbox opens. */
        toolboxActions?: ToolboxActions | (() => ToolboxActions | null | undefined);
        /** Runs before any Discord REST request is sent. Mutate request.body to rewrite JSON, return { cancel: true } to cancel. */
        onBeforeRestRequest?(request: Equicord.OutgoingRestRequest): void | Equicord.Cancel;
        /** Declarative slash commands registered automatically while the plugin is running. */
        commands?: readonly Equicord.SlashCommand[];
        /** Profile badges added while the plugin is running. */
        userProfileBadges?: readonly Equicord.ProfileBadge[];
        /** Shown after names in member lists and the DM list, see equicord.memberListDecorators. */
        renderMemberListDecorator?: Equicord.MemberListDecoratorFactory;
        renderVoiceUserDecorator?: Equicord.MemberListDecoratorFactory;
        /** Inline decoration in the native guild channel list on Windows x64. */
        renderChannelListDecorator?: Equicord.ChannelListDecoratorFactory;
        /** Render an icon next to the nickname in a user profile. */
        renderNicknameIcon?: Equicord.NicknameIconFactory;
        /** Context menu patches by navId, see equicord.ui.contextMenus.addPatch. */
        contextMenus?: Record<string, Equicord.NavContextMenuPatchCallback>;
        headerBarButton?: Equicord.HeaderBarButtonData;
        /** Added near Member Since in user profiles. Higher priorities render first. */
        renderProfileSection?: { render: Equicord.ProfileSectionFactory; priority?: number; includeModal?: boolean; };
        renderProfileTab?: { label: string; render: Equicord.ProfileTabFactory; priority?: number; isVisible?: Equicord.ProfileTabVisibility; };
        /** Added after the profile sections. Higher priorities render first. */
        renderProfileCollection?: { render: Equicord.ProfileCollectionFactory; priority?: number; };
    }

    /** Values of equicord.commands.ApplicationCommandOptionType: SUB_COMMAND 1, STRING 3, INTEGER 4, BOOLEAN 5,
     * USER 6, CHANNEL 7, ROLE 8, MENTIONABLE 9, NUMBER 10, ATTACHMENT 11. */
    type ApplicationCommandOptionType = 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11;
    /** Values of equicord.commands.ApplicationCommandInputType: BUILT_IN 0, BUILT_IN_TEXT 1. */
    type ApplicationCommandInputType = 0 | 1 | 2 | 3 | 4;

    interface CommandChoice {
        name: string;
        value: string | number;
        label?: string;
        displayName?: string;
    }

    interface CommandOption {
        name: string;
        displayName?: string;
        description: string;
        displayDescription?: string;
        type: ApplicationCommandOptionType;
        required?: boolean;
        choices?: CommandChoice[];
        /** The options of a SUB_COMMAND. */
        options?: CommandOption[];
        /** A SUB_COMMAND can have its own, the command's runs otherwise. */
        execute?: Command["execute"];
    }

    /** A number for INTEGER and NUMBER, a boolean for BOOLEAN, the id for USER, CHANNEL, ROLE and MENTIONABLE. */
    interface CloudUpload {
        id: string;
        filename: string;
        size: number;
        mimeType: string;
        isImage: boolean;
        isVideo: boolean;
        item: {
            file: {
                name: string;
                size: number;
                type: string;
                lastModified: number;
                bytes(): Promise<Uint8Array>;
                arrayBuffer(): Promise<ArrayBuffer>;
                text(): Promise<string>;
            };
            platform: number;
        };
    }

    interface CommandArgument {
        type: ApplicationCommandOptionType;
        name: string;
        value: any;
        focused: undefined;
        options: CommandArgument[];
    }

    interface CommandContext {
        /** Only { id } when equicord.stores does not know the channel. */
        channel: Record<string, any> & { id: string; };
        guild?: Record<string, any>;
        readonly messageReference?: OutgoingMessage["messageReference"];
    }

    type CommandReturnValue = void | { content: string; };

    /** Typed as `/name value value` or `/name option:value option:"two words"`. The last string option takes the rest
     * of the text. A choice matches its value or name. */
    interface Command {
        name: string;
        displayName?: string;
        description: string;
        displayDescription?: string;
        usage?: undefined;
        options?: CommandOption[];
        /** BUILT_IN_TEXT, the default, sends the content execute returns in place of the command. BUILT_IN ignores it. */
        inputType?: ApplicationCommandInputType;
        /** When this returns false the text is sent as a normal message. */
        predicate?(ctx: CommandContext): boolean;
        execute(args: CommandArgument[], ctx: CommandContext): CommandReturnValue | Promise<CommandReturnValue>;
    }

    interface TextCommandContext {
        readonly channelId: string;
        readonly content: string;
        readonly rawArgs: string;
        readonly args: readonly string[];
        readonly message: Equicord.OutgoingMessage;
    }

    type TextCommandResult = void | { content: string; } | { reply: string; } | { cancel: boolean; };

    /** A command that reads its own text. `usage` is shown in the command picker. */
    interface TextCommand {
        readonly name: string;
        readonly description?: string;
        readonly usage: string;
        readonly inputType?: ApplicationCommandInputType;
        execute(ctx: TextCommandContext): TextCommandResult | Promise<TextCommandResult>;
    }

    type SlashCommand = Command | TextCommand;

    interface CommandInfo {
        readonly plugin: string;
        readonly name: string;
        readonly description: string;
        readonly usage: string;
    }

    interface OutgoingRestRequest {
        readonly method: "GET" | "POST" | "PUT" | "DELETE" | "PATCH";
        url: string;
        body: any;
    }

    interface OutgoingMessage extends EditedMessage {
        readonly tts?: boolean;
        readonly stickerIds?: string[];
        readonly messageReference?: { channel_id: string; message_id: string };
        nonce: string;
        /** Added to the flags Discord gets, such as 4096 for a silent message or 4 to hide embeds. */
        flags: number;
    }

    interface EditedMessage {
        readonly validNonShortcutEmojis: { id: string; name: string; originalName: string; animated: boolean; guildId?: string }[];
        readonly invalidEmojis: EditedMessage["validNonShortcutEmojis"];
        content: string;
    }

    interface SendMessageOptions {
        readonly uploads: readonly { id: string | number; filename: string; uploaded_filename?: string; description?: string }[];
        readonly command: unknown | null;
        readonly location: string;
        readonly stickerIds: string[];
        readonly stickers: string[];
        readonly messageReference?: OutgoingMessage["messageReference"];
        readonly channelId: string;
        readonly content: string;
    }

    interface SendMessageProps {
        readonly uploads: SendMessageOptions["uploads"];
        readonly hasStickers: boolean;
        readonly content: string;
        readonly channel: Record<string, any>;
    }

    interface MessageLinkTooltip {
        id: string;
        /** Attach to the source's native reply header for this target (Windows x64). */
        reply?: boolean;
        channelId: string;
        messageId: string;
        targetChannelId: string;
        targetMessageId: string;
        /** Plain text, up to 4096 UTF-8 bytes. */
        tooltip: string;
    }

    interface ReplyPreviewHoverEvent {
        readonly channelId: string;
        readonly messageId: string;
        readonly entered: boolean;
    }

    /** Identifies the visible source row containing the Forwarded header. */
    type ForwardPreviewHoverEvent = ReplyPreviewHoverEvent;

    interface InlineLinkHoverEvent {
        /** The visible message containing the link. */
        readonly channelId: string;
        readonly messageId: string;
        /** The destination from the native link action. */
        readonly targetChannelId: string;
        readonly targetMessageId: string;
        readonly entered: boolean;
    }

    interface SpoilerRevealEvent {
        readonly messageId: string;
        readonly channelId: string;
        /** Native spoiler ID in this message, independent of character positions. */
        readonly spanIndex: number;
        readonly ctrlKey: boolean;
        readonly shiftKey: boolean;
        readonly altKey: boolean;
    }

    type VideoPlaybackRate = 0.5 | 0.75 | 1 | 1.2 | 1.5 | 2 | 3;
    interface AudioPlayback {
        /** Opaque ID of the mounted native audio player and its current backend. */
        readonly playerId: string;
        readonly playing: boolean;
        readonly rate: number;
        /** Both timeline fields are omitted when the native clock is unavailable. */
        readonly positionSeconds?: number;
        readonly durationSeconds?: number | null;
    }
    interface VideoPlayback {
        /** Opaque ID scoped to this live player and backend. Never a media URL. */
        playerId: string;
        surface: "viewer" | "inline";
        playing: boolean;
        positionSeconds: number;
        durationSeconds: number | null;
        rate: number;
    }
    type VideoControl = { playerId: string; } & (
        | { action: "play" | "pause"; }
        | { action: "setRate"; rate: VideoPlaybackRate; }
        | { action: "seek"; positionSeconds: number; }
    );

    type VoiceMessagePlaybackRate = 0.75 | 1 | 1.5 | 2;
    interface VoiceMessagePlayback {
        readonly channelId: string;
        readonly messageId: string;
        /** Opaque per-stream ID. Null before the stream starts and after it ends. */
        readonly playerId: string | null;
        readonly playing: boolean;
        readonly positionSeconds: number;
        readonly durationSeconds: number | null;
        readonly rate: number;
    }

    /** Pass playerId to reject controls if the message restarts. setRate always requires it. */
    type VoiceMessageControl = { channelId: string; messageId: string; } & (
        | { action: "play" | "pause" | "cycleRate"; playerId?: string; }
        | { action: "seek"; positionSeconds: number; playerId?: string; }
        | { action: "setRate"; playerId: string; rate: VoiceMessagePlaybackRate; }
    );

    /**
     * The latest openCaptureSourcePicker outcome of this plugin for one stream key.
     * "submitted": the stock chooser that this request opened submitted its selected source while the same owned
     * stream stayed active in the same account and voice session, before and after the stock call.
     * applied turns true only when the sender's first publication frame confirms the exact source ID
     * within five seconds of submission on the same active share. It stays false without that evidence
     * and returns to false on a new observed submission or a change of share or plugin lifetime.
     * Only a submission from the GoLivePicker our request opened counts. The request is refused ("unavailable")
     * while another stock chooser is open. "dismissed": our picker closed or was replaced without a submission.
     * "expired": no submission or observed dismissal within five minutes.
     */
    type CaptureSourceSelection = { readonly streamKey: string; readonly applied: boolean; } & (
        | { readonly state: "queued"; }
        /** IDs in the last rendered source grid for this chooser, in native order.
         * Omitted until observed. Tiles without an ID are excluded. */
        | { readonly state: "open"; readonly sourceIds?: readonly string[]; }
        /** source "none": the stock submission carried no source ID. "unreadable": it was not a short UTF-8 string. */
        | { readonly state: "submitted"; readonly sourceId: string | null; readonly source: "id" | "none" | "unreadable"; }
        | {
            readonly state: "ended";
            readonly reason: "stopped" | "account" | "stream" | "expired" | "superseded" | "unavailable" | "dismissed";
        }
    );

    interface StreamQuality {
        readonly frameRates: readonly number[];
        /** A resolution of zero represents Source. */
        readonly resolutions: readonly number[];
        readonly frameRate: number | null;
        readonly resolution: number | null;
    }

    interface VoicePanelSettings {
        /** Open the native microphone or speaker menu from its own control. */
        inputDevice?: boolean;
        outputDevice?: boolean;
        /** Show the native stream menu control while this account is sharing. */
        manageStreams?: boolean;
        /** Offer Change Stream when Phoenix allows the user to pick another window. */
        changeSource?: boolean;
        /** Expose the host's quality choices while this account is sharing. */
        streamQuality?: boolean;
        /** Open the camera menu only when Phoenix exposes its trigger. */
        cameraDevice?: boolean;
        inputVolume?: boolean;
        outputVolume?: boolean;
        showInputVolumeHeader?: boolean;
        showOutputVolumeHeader?: boolean;
        expanded?: boolean;
    }

    /** The signed-in account's current voice or call connection. */
    interface VoiceConnection {
        readonly channelId: string;
        /** Null in a DM or group call. */
        readonly guildId: string | null;
        readonly selfMute: boolean;
        readonly selfDeaf: boolean;
    }

    type VoiceAudioDeviceKind = "input" | "output";

    interface VoiceAudioDevice {
        readonly id: string;
        readonly label: string;
    }

    interface VoiceAudioDevices {
        readonly input: readonly VoiceAudioDevice[];
        readonly output: readonly VoiceAudioDevice[];
    }

    /** One native device menu: its rows in order and the ID the menu checks. */
    interface VoiceAudioDeviceMenu {
        /** Includes the native default entry, whose ID is "default". */
        readonly devices: readonly VoiceAudioDevice[];
        /** The normalized selected ID, or null when the menu checks no row. */
        readonly selected: string | null;
    }

    interface VoiceAudioDeviceState {
        readonly input: Equicord.VoiceAudioDeviceMenu;
        readonly output: Equicord.VoiceAudioDeviceMenu;
    }

    /** A Go Live stream key split into its parts. */
    interface StreamKeyParts {
        readonly streamKey: string;
        readonly kind: "guild" | "call";
        /** Null for a DM or group call stream. */
        readonly guildId: string | null;
        readonly channelId: string;
        readonly ownerId: string;
    }

    /** An active stream. Voice states report every share. Viewers, pause and region come from STREAM_CREATE
     * and STREAM_UPDATE, which Discord only sends for streams this session shares or watches, and are null
     * until observed. */
    interface StreamState extends StreamKeyParts {
        readonly viewerIds: readonly string[] | null;
        readonly paused: boolean | null;
        readonly region: string | null;
    }

    type StreamChange =
        | { readonly type: "create" | "update"; readonly streamKey: string; readonly stream: StreamState; }
        /** reason and unavailable are copied from a matching STREAM_DELETE, otherwise null and false. */
        | { readonly type: "delete"; readonly streamKey: string; readonly stream: null; readonly reason: string | null; readonly unavailable: boolean; };

    interface VoiceJoinOptions {
        /** Required only when the channel is not cached. A cached channel supplies its own server. */
        guildId?: string | null;
        /** Defaults to the current self mute, deafen and camera state. */
        selfMute?: boolean;
        selfDeaf?: boolean;
        selfVideo?: boolean;
    }

    interface ComposerReply {
        readonly messageId: string;
        readonly mention: boolean;
        /** The native mention toggle is available. Null when the controls are unavailable. */
        readonly canMention: boolean | null;
    }

    interface ComposerState {
        readonly channelId: string;
        readonly pane: "main" | "sidebar";
        readonly draft: string;
        readonly selection: { readonly start: number; readonly end: number } | null;
        readonly composing: boolean;
        /** Native recording or preview bar visibility, null when unobserved. Does not report microphone activity. */
        readonly voiceRecorderOpen: boolean | null;
        readonly voiceRecorderPhase: "recording" | "finishing" | "preview" | "sending" | null;
        readonly reply: ComposerReply | null;
        /** Inline editor target. A null messageId means closed. A null edit means unavailable. */
        readonly edit: { readonly messageId: string | null } | null;
        readonly attachments: readonly ComposerAttachment[] | null;
        /** Native pending sticker IDs. Empty when cleared, null when unavailable. */
        readonly stickerIds: readonly string[] | null;
    }

    /** Native composer snapshot before validation. Only content can be replaced. */
    interface ComposerSubmit {
        readonly channelId: string;
        readonly pane: ComposerState["pane"];
        readonly content: string;
        readonly reply: { readonly messageId: string; readonly mention: boolean; readonly canMention: boolean } | null;
        readonly edit: ComposerState["edit"];
        readonly attachments: readonly ComposerAttachment[];
        readonly stickerIds: ComposerState["stickerIds"];
        /** A generated file is queued for this channel and has yet to reach the native tray. */
        readonly pendingAttachments: boolean;
    }

    interface ComposerAttachment {
        /** Local staging key. */
        readonly id: string;
        readonly filename: string;
        /** Native tray spoiler setting. Null when unavailable. */
        readonly spoiler: boolean | null;
        /** Image dimensions reported by the mounted tray once its preview is ready. */
        readonly width?: number;
        readonly height?: number;
        /** True when the calling plugin staged this file. Only `getAttachments` reports it, never `getState`. */
        readonly owned?: boolean;
        /** Voice message metadata a plugin staged with the file. */
        readonly voice?: ComposerVoiceMetadata;
    }

    interface ComposerVoiceMetadata {
        readonly durationSeconds: number;
        /** Base64 of up to 256 amplitude bytes, as produced by `audio.analyzeVoiceMessage`. */
        readonly waveform: string;
    }

    interface ComposerAttachmentOptions {
        /** Send this single `.ogg` file as a voice message with this duration and waveform. */
        readonly voice?: ComposerVoiceMetadata;
    }

    interface MessageSelectionEvent {
        readonly channelId: string;
        readonly messageId: string;
        readonly selectedText: string;
    }

    interface MessageClickEvent {
        readonly target: { messageId: string; channelId: string };
        readonly defaultPrevented: boolean;
        readonly type: "click";
        readonly clientX: number;
        readonly clientY: number;
        readonly button: 0;
        /** Elapsed milliseconds between the matching native pointer press and release. */
        readonly heldMs?: number;
        /** Native selection when both endpoints belong to this message in the clicked window. */
        readonly selectedText?: string;
        /** The click count, 2 for a double click. */
        readonly detail: number;
        readonly ctrlKey: boolean;
        readonly altKey: boolean;
        readonly shiftKey: boolean;
        readonly metaKey: boolean;
        preventDefault(): void;
        stopPropagation(): void;
    }

    /** A cancelled send stays in the chat as a failed message. */
    interface Cancel {
        cancel: boolean;
    }

    interface RequestOptions {
        /** API path without the version, such as /users/@me. */
        url: string;
        query?: Record<string, string | number | boolean | null | undefined>;
        body?: Json;
        file?: { field?: string; filename: string; contentType: string; bytes: Uint8Array };
        headers?: Record<string, string>;
    }

    interface Response<T = any> {
        status: number;
        ok: boolean;
        headers: Record<string, string>;
        body: T;
        text: string;
    }

    type Request = <T = any>(options: RequestOptions | string) => Promise<Response<T>>;

    interface ChannelMessageSearchOptions {
        /** Guild containing the channel. Omit for a DM or group DM. */
        guildId?: string | null;
        /** Discord search filters, such as content, author_id and sort_order. */
        query?: RequestOptions["query"];
        /** Zero-based search offset, from 0 to 5000. Defaults to 0. */
        offset?: number;
        /** Search page size, from 1 to 25. Defaults to 25. */
        limit?: number;
    }

    interface MessageSearchHit {
        readonly id: string;
        readonly channel_id: string;
        readonly hit?: boolean;
        readonly content?: string;
        readonly attachments?: readonly { filename?: string }[];
        readonly author?: { username?: string };
        readonly [key: string]: unknown;
    }

    type ChannelMessageSearchResult =
        | { status: "indexing" }
        | { status: "ready"; hits: readonly MessageSearchHit[]; total: number };

    type SurfaceId = "gifPicker" | "base" | "sidebar" | "guildBar" | "channelList" | "membersList" | "titleBar" | "headerBar" | "userArea"
        /** The chat pane's message column. Mounted while the rows are culled. */
        | "messageList"
        /** The composer region: text field, attachment tray and reply bar. */
        | "composer"
        /** The host of native modals. */
        | "modal"
        /** The profile popout. */
        | "profilePopout"
        /** The scrolling member list inside the members panel (`membersList` is the panel). */
        | "memberList"
        /** Each member row in the member list, one element per member. */
        | "memberRow"
        /** The voice connection panel. Its native id comes from the binary and is not confirmed on screen yet. */
        | "voicePanel";

    interface SurfaceElement {
        readonly id: string;
        readonly surface: SurfaceId;
        readonly nativeId?: string;
        readonly nativeKey?: string;
        contains(node: unknown): boolean;
        getBoundingClientRect(): Readonly<{
            x: number; y: number; width: number; height: number;
            top: number; left: number; right: number; bottom: number;
        }>;
    }

    interface SurfaceNativeEvent<Target, Type extends string> {
        readonly type: Type;
        readonly target: Target;
        readonly relatedTarget: Target | null;
        readonly cancelable: boolean;
        readonly defaultPrevented: boolean;
        composedPath(): Target[];
        preventDefault(): void;
        stopPropagation(): void;
    }

    interface SurfacePointerEvent {
        readonly type: "mousedown" | "mouseover" | "mouseout" | "mousemove" | "mouseenter" | "mouseleave";
        readonly nativeEvent: SurfaceNativeEvent<SurfaceElement, SurfacePointerEvent["type"]>;
        composedPath(): SurfaceElement[];
        readonly cancelable: boolean;
        readonly defaultPrevented: boolean;
        preventDefault(): void;
        stopPropagation(): void;
        isDefaultPrevented(): boolean;
        isPropagationStopped(): boolean;
        readonly clientX: number;
        readonly clientY: number;
        readonly button: number;
        readonly buttons: number;
        readonly detail: number;
        readonly ctrlKey: boolean;
        readonly altKey: boolean;
        readonly shiftKey: boolean;
        readonly metaKey: boolean;
        readonly currentTarget: SurfaceElement;
        readonly target: SurfaceElement;
        readonly relatedTarget: SurfaceElement | null;
    }

    interface SurfaceFocusTarget extends Partial<Omit<SurfaceElement, "id">> {
        readonly id: string;
    }

    interface SurfaceFocusEvent {
        readonly type: "focus" | "blur";
        readonly focusVisible: boolean;
        readonly nativeEvent: SurfaceNativeEvent<SurfaceFocusTarget, SurfaceFocusEvent["type"]>;
        composedPath(): SurfaceFocusTarget[];
        readonly cancelable: false;
        readonly defaultPrevented: false;
        preventDefault(): void;
        stopPropagation(): void;
        isDefaultPrevented(): false;
        isPropagationStopped(): boolean;
        readonly currentTarget: SurfaceElement;
        readonly target: SurfaceFocusTarget;
        readonly relatedTarget: SurfaceFocusTarget | null;
    }

    interface SurfaceProvidedProps {
        /** Native CSS declarations, using camelCase or kebab-case property names. */
        style?: Readonly<Record<string, string | number | undefined>>;
        ref?: (element: SurfaceElement | null) => void;
        onMouseDownCapture?: (event: SurfacePointerEvent) => void;
        onMouseOverCapture?: (event: SurfacePointerEvent) => void;
        onMouseOutCapture?: (event: SurfacePointerEvent) => void;
        /** Fires when the pointer enters this surface, including its descendants. */
        onMouseEnterCapture?: (event: SurfacePointerEvent) => void;
        /** Fires when the pointer leaves this surface and all of its descendants. */
        onMouseLeaveCapture?: (event: SurfacePointerEvent) => void;
        onMouseMoveCapture?: (event: SurfacePointerEvent) => void;
        onFocusCapture?: (event: SurfaceFocusEvent) => void;
        onBlurCapture?: (event: SurfaceFocusEvent) => void;
        [attribute: `data-${string}`]: string | undefined;
    }

    interface FetchInit {
        method?: "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD";
        headers?: Record<string, string>;
        body?: string | ArrayBuffer | ArrayBufferView | URLSearchParams;
    }

    interface FetchResponse {
        readonly url: string;
        readonly bytesBase64: string | null;
        readonly redirected: boolean;
        readonly status: number;
        readonly ok: boolean;
        readonly headers: {
            get(name: string): string | null;
            has(name: string): boolean;
        };
        text(): Promise<string>;
        json<T = any>(): Promise<T>;
        bytes(): Promise<Uint8Array>;
        arrayBuffer(): Promise<ArrayBuffer>;
    }

    enum AudioType {
        URL = "url",
        DATA = "data-uri",
        BLOB = "blob",
        PATH = "file-path",
        DISCORD = "discord",
        OTHER = "other",
    }

    interface PreprocessAudioData {
        audio: string;
        readonly explicitSpeed?: boolean;
        readonly type: AudioType;
        /** 0 to 100. */
        volume: number;
        /** 0.0625 to 16. */
        speed: number;
    }

    type AudioProcessor = (data: PreprocessAudioData) => void;

    interface AudioPlayerOptions {
        analyze?: boolean;
        sampleCount?: number;
        /** Prepare an RMS waveform when decoding the clip. */
        waveform?: boolean;
        /** 0 to 100, 100 by default. */
        volume?: number;
        /** 0.0625 to 16, 1 by default. */
        speed?: number;
        /** Load now. Without persistent this lasts until the first playback ends. */
        preload?: boolean;
        /** Keep the audio loaded after it ends, until delete. */
        persistent?: boolean;
        onEnded?: () => void;
        onError?: (error: Error) => void;
    }

    interface AudioPlayer {
        audio: string;
        readonly type: AudioType;
        /** Null when nothing is loaded. */
        readonly duration: Promise<number> | null;
        readonly samples: Promise<number[] | null> | null;
        /** Base64 amplitude bytes, or null when unloaded, disabled or unavailable. */
        readonly waveform: Promise<string | null> | null;
        time: Promise<number> | null;
        paused: Promise<boolean> | null;
        muted: Promise<boolean> | null;
        volume: number;
        speed: number;
        preload: boolean;
        persistent: boolean;
        load(): void;
        loop(): void;
        play(): void;
        pause(): void;
        stop(restart?: boolean): void;
        restart(): void;
        seek(time: number): void;
        mute(): void;
        unmute(): void;
        delete(): void;
    }

    type VoicePreview = Readonly<Pick<AudioPlayer, "duration" | "waveform" | "time" | "paused" | "play" | "pause" | "seek" | "delete">> & {
        stop(): void;
    };

    interface MessageNotification {
        readonly channelId: string;
        readonly messageId: string;
        /** Whether Phoenix's window had focus. */
        readonly focused: boolean;
    }

    interface Modifiers {
        right?: Partial<Record<"ctrl" | "alt" | "shift" | "meta", boolean>>;
        ctrl: boolean;
        alt: boolean;
        shift: boolean;
        /** The Windows or Command key. */
        meta: boolean;
    }

    /** A key going down or up in a focused Phoenix window. A before handler of "equicord:keydown" that returns false
     * keeps the key from Phoenix, so a text input does not type it either. Windows and Linux x64 only. */
    interface KeyEvent extends Modifiers {
        code?: string;
        /** GPUI's lowercase name: "k", "1", "f9", "escape", "enter", "space", "backspace", "up", "pageup". */
        key: string;
        /** The text the key types with the held modifiers, like "K" for shift+k. */
        keyChar: string | null;
        textInputFocused?: boolean | null;
        /** The exact focused editor at key dispatch on Windows x64. Omitted for other inputs or uncertain focus. */
        composer?: Pick<ComposerState, "channelId" | "pane">;
        /** Only on "equicord:keydown". True for an auto repeat. */
        repeat?: boolean;
    }

    /** A scroll in a Phoenix window, signed like the DOM: positive deltaY scrolls down. Windows and Linux x64 only. */
    interface WheelEvent extends Modifiers {
        deltaX: number;
        deltaY: number;
        /** 0 for pixels, 1 for lines, as in the DOM. */
        deltaMode: 0 | 1;
    }

    /** A mouse button going up in a Phoenix window, numbered like the DOM. A before handler of "equicord:mouseup" or
     * "equicord:auxclick" that returns false keeps the release from Phoenix. Windows and Linux x64 only. */
    interface MouseEvent extends Modifiers {
        /** 0 left, 1 middle, 2 right, 3 back, 4 forward. */
        button: 0 | 1 | 2 | 3 | 4;
        /** The buttons still held, 1 left, 2 right, 4 middle, 8 back, 16 forward. */
        buttons: number;
        /** Logical pixels from the window's top left. */
        clientX: number;
        clientY: number;
        /** The click count. */
        detail: number;
    }

    interface ChannelTypingIndicator {
        tooltip: string;
        dots: boolean;
        avatars: { id: string; name: string; url: string; }[];
    }

    interface PickedFile {
        name: string;
        bytes: Uint8Array;
        audio?: { duration: number; waveform: string };
        preview?(callbacks?: Pick<AudioPlayerOptions, "onEnded" | "onError">): AudioPlayer;
    }

    interface VoiceMessageReply {
        messageId: string;
        authorId: string;
        shouldMention: boolean;
        showMentionToggle: boolean;
    }

    /** Rust functions registered with plugins::natives. Missing when the patch behind one failed. */
    interface Natives {
        voiceRecording?(id: number): {
            loading?: boolean;
            devices?: string[];
            seconds?: number;
            finishing?: boolean;
            file?: PickedFile;
            error?: string;
        } | undefined;
        replaceLastInDraft?(replacement: string, channelId: string, draft: string, match: string, position?: { start: number; caret: number; }): void;
        setDraft?(text: string, channelId?: string): void;
        insertText?(text: string, channelId?: string): void;
        beginMessageReply?(channelId: string, messageId: string, mention: boolean): boolean;
        clearComposerReply?(channelId: string, messageId: string): boolean;
        jumpToComposerMessage?(channelId: string, messageId: string): boolean;
        jumpToComposerReply?(channelId: string, messageId: string): boolean;
        setComposerReplyMention?(channelId: string, messageId: string, mention: boolean): boolean;
        focusComposer?(channelId: string): boolean;
        beginMessageEdit?(channelId: string, messageId: string): boolean;
        cancelMessageEdit?(channelId: string, messageId: string): boolean;
        /** Pass true to require the current SidebarChat view and receive its opaque mount token. */
        getComposerState?(channelId: string, requireSidebar?: boolean): (Equicord.ComposerState & { readonly sidebarMount?: string }) | undefined;
        getComposerAttachments?(channelId: string): Equicord.ComposerAttachment[] | undefined;
        removeComposerAttachment?(channelId: string, id: string): boolean;
        getComposerReply?(channelId: string): Equicord.ComposerReply | undefined;
        setComposerSelection?(channelId: string, start: number, end: number): boolean;
        getComposerSelection?(channelId: string): { start: number; end: number } | undefined;
        setSilentTyping?(enabled: boolean, checkChannel?: boolean): void;
        /** Opens a channel in Phoenix's window, at a message when one is given. Leave guildId out for DMs. */
        openChannel?(channelId: string, guildId?: string | null, messageId?: string | null): boolean;
        /**
         * Queue Quick Switcher in the main workspace on Windows x64. Closes an open picker.
         * A new picker accepts a single-line query up to 512 UTF-8 bytes. Pending actions
         * expire after five seconds or when the plugin, workspace, window or account changes.
         */
        toggleQuickSwitcher?(query?: string): boolean;
        /** Native settings destinations in the current build. Phoenix controls page availability. */
        getUserSettingsPages?(): string[];
        /** Queue navigation by catalog ID, such as appearance_sidebar_item. Same lifetime as toggleQuickSwitcher. */
        openUserSettings?(id: string): boolean;
        /** Last RailModel reload. Undefined until observed. Changes emit equicord:guild-folders-expanded. */
        getExpandedFolders?(): string[] | undefined;
        /** Ordered native rail records. Undefined until observed. Changes emit equicord:guild-folders-changed. */
        getGuildFolders?(): Equicord.GuildFolder[] | undefined;
        toggleFolder?(folderId: string): boolean;
        setFolderExpanded?(folderId: string, expanded: boolean): boolean;
        collapseAllFolders?(): boolean;
        canInterceptComposerSubmit?(): boolean;
        canRecordVoiceMessage?(): boolean;
        startVoiceRecording?(channelId: string): boolean;
        canStopVoiceRecording?(): boolean;
        stopVoiceRecording?(channelId: string): boolean;
        /** Queue the native stream picker for the current voice channel. The user chooses what to share. */
        openGoLive?(channelId: string): boolean;
        /**
         * Windows x64. Queue the stock source chooser for your own active stream. The user or selectCaptureSource can choose a tile.
         * Read the outcome with captureSourceSelection. A submission can precede confirmation.
         */
        openCaptureSourcePicker?(streamKey: string): boolean;
        /** The outcome of this plugin's latest openCaptureSourcePicker for streamKey, or undefined. */
        captureSourceSelection?(streamKey: string): Equicord.CaptureSourceSelection | undefined;
        /** Windows x64. Queue a native tile click in the caller's open Change Stream picker.
         * This may submit immediately. True only means queued. The exact ID must be unique
         * in the last grid and the next render of the same picker. */
        selectCaptureSource?(request: { streamKey: string; sourceId: string; }): boolean;
        /** Windows x64. Plain native audio attachments share the video controller's speed choices. */
        canObserveAudioPlayback?(): boolean;
        getAudioPlayback?(playerId: string): Equicord.AudioPlayback | undefined;
        /** Seeking requires the native AudioView timeline and a known duration. */
        canSeekAudioPlayback?(): boolean;
        /** Play and pause require a fresh foreground draw of the requested AudioView. */
        canToggleAudioPlayback?(): boolean;
        controlAudioPlayback?(request: Equicord.VideoControl): boolean;
        /** Available when both the native video player and foreground frame observer are installed. */
        canObserveVideoPlayback?(): boolean;
        /** Omit the ID for the single active viewer. Pass an observed player ID for that viewer or inline chat video. */
        getVideoPlayback?(playerId?: string): Equicord.VideoPlayback | undefined;
        /** Queue a native action for that player on Windows x64. Stale player IDs are rejected. */
        controlVideo?(request: Equicord.VideoControl): boolean;
        /** Last observed state of the mounted native voice message on Windows x64. */
        getVoiceMessagePlayback?(channelId: string, messageId: string): Equicord.VoiceMessagePlayback | undefined;
        /** A temporary speed change requires a playing stream with the matching ID. */
        canSetVoiceMessageRate?(): boolean;
        canObserveVoiceMessagePlayback?(): boolean;
        canAnalyzeVoiceMessage?(): boolean;
        canPreviewVoiceMessage?(): boolean;
        /** setRate applies to the current stream. Only cycle the saved account speed on explicit user input. */
        controlVoiceMessage?(request: Equicord.VoiceMessageControl): boolean;
        /** Request native voice sliders on Windows x64. Pass null to release this plugin’s controls. */
        setVoicePanel?(settings: Equicord.VoicePanelSettings | null): boolean;
        /** Last choices in the active voice panel. Undefined when unobserved or disconnected. */
        getStreamQuality?(channelId: string): Equicord.StreamQuality | undefined;
        /** Windows x64. Whether this build can change the account's own stream quality. */
        canSetStreamQuality?(): boolean;
        /** Queue a frame rate and/or resolution (0 is Source) for the account's own stream in this voice channel.
         * Each value must be one Phoenix currently offers, never an upsell or a disabled choice, or nothing changes.
         * False when not sharing there. `equicord.gateway.on("equicord:stream-quality", ...)` then reports
         * `{ channelId, applied, frameRate, resolution }`. Throws for malformed options. */
        setStreamQuality?(channelId: string, quality: { frameRate?: number | null; resolution?: number | null; }): boolean;
        /** Queue a native side chat. Opens expire on unload or account change.
         * Pass null during cleanup to dismiss the plugin pane. Returns whether the request was queued. */
        setSidebarChat?(channelId: string | null): boolean;
        /**
         * Windows. Keep Phoenix's window above other applications: the focused Phoenix window, else the account
         * frame. Phoenix has no chat popout window, so this pins the frame that hosts the side chat. One plugin owns
         * the pin; it is released when that plugin passes false or stops. Waits for a window during startup.
         * Throws when another plugin owns the pin.
         */
        setAlwaysOnTop?(enabled: boolean): boolean;
        /** Windows. Whether the pinned window is currently topmost. */
        isAlwaysOnTop?(): boolean;
        openUserProfile?(userId: string): boolean;
        emojiForShortcode?(name: string): string | undefined;
        shortcodeForEmoji?(emoji: string): string | undefined;
        searchEmoji?(query: string): string[];
        emojiCategory?(index: number): string[];
        nativePollCounts?(): boolean;
        setMutualServerDetails?(userId: string | null, details?: Record<string, string>): boolean;
        /** Opens your profile popout above `trigger`, your server profile when a guild is given. */
        openAccountPanelProfile?(guildId: string | null, trigger: { x: number; y: number; width: number; height: number; }): boolean;
        /** Whether the anonymise button is on for each upload the composer shows, in the order the message sends them. */
        anonymisedUploads?(): boolean[];
        mediaHoverBlur?(): boolean;
        inviteDefaults?(): boolean;
        setUwuLabels?(config: { replacements: [string, string][]; endings: string[]; } | null): void;
        setChannelBadges?(badges: Record<string, { text: string; tooltip?: string; color: string; defaultColor?: string; }> | null, single?: boolean): boolean;
        setChannelTyping?(channels: Record<string, ChannelTypingIndicator> | null): void;
        setChannelUnread?(counts: Record<string, number> | null, limit?: boolean): void;
        setCharacterCounter?(colorEffects: boolean | null): boolean;
        /** Whether your camera is on, null before Phoenix has a voice client. */
        selfVideo?(): boolean | null;
        /** Turns your camera on or off the way Phoenix's Toggle Camera keybind does. False when it can't. */
        toggleSelfVideo?(): boolean;
        showToast?(text: string, kind?: number | "info" | "success" | "warning" | "danger" | "critical"): void;
        speak?(text: string, rate?: number, volume?: number, voice?: string): void;
        requestSpeechVoices?(): void;
        voiceModelCache?(action: "size" | "clear"): number;
        hasVoicePlayerButton?(): boolean;
        voiceMessageReply?(channelId: string, userId: string, clear?: VoiceMessageReply): VoiceMessageReply | undefined;
        restoreVoicePlayback?(request?: { channelId: string; messageId: string; position: number; playing: boolean; rate?: number }): boolean;
        cancelVoiceTranscription?(id: string): boolean;
        transcribeVoiceMessage?(request: {
            id: string;
            url: string;
            model: string;
            gpu: boolean;
            quantized: boolean;
            language: string;
            translate: boolean;
            download?: string;
        }): boolean | { file: string; bytes: number };
        openExternal?(url: string): void;
        searchIconSource?(query: string): string[] | undefined;
        spawnMpv?(url: string): boolean;
        messageLoggerFiles?(account: string, operation: "buffer" | "forget-buffer" | "preview" | "save" | "clear" | "open" | "logs" | "choose-media" | "choose-logs" | "reveal" | "usage", url?: string, limit?: number): boolean;
        downloadToDownloads?(url: string, filename?: string): boolean;
        downloadAttachment?(url: string, filename?: string): boolean;
        downloadAttachments?(messageId: string, files: { name: string; urls: string[] }[]): boolean;
        randomHex?(bytes: number): string;
        showItemInFolder?(path: string): boolean;
        copyToClipboard?(text: string): boolean;
        readClipboard?(): string;
        toggleDevTools?(): boolean;
        resolveTimeZone?(zone?: string, ms?: number): {
            valid: boolean;
            timeZone?: string;
            offsetSeconds?: number;
            abbreviation?: string;
        };
        getSpotifyState?(): {
            service: string;
            id: string;
            name: string;
            artist: string;
            album?: string;
            link?: string;
            isPlaying: boolean;
            positionMs: number;
            durationMs: number;
            shuffling?: boolean;
            repeating?: boolean;
            volume?: number | null;
        } | null;
        setSpotifyVolume?(trackId: string, volume: number): boolean;
        seekSpotify?(trackId: string, fraction: number): boolean;
        setDevBanner?(text: string | null): boolean;
        setTypingTweaks?(data: {
            showAvatars: boolean;
            showRoleColors: boolean;
            alternativeFormatting: boolean;
            users: Array<{ id: string; name: string; avatarUrl?: string; color?: string }>;
        } | null): boolean;
        setMusicLyrics?(data: { trackId: string; line: string } | null): boolean;
        setExternalMusicState?(data: {
            service: string;
            id: string;
            name: string;
            artist: string;
            album?: string;
            link?: string;
            isPlaying: boolean;
            positionMs: number;
            durationMs: number;
            shuffling?: boolean;
            repeating?: boolean;
        } | null): boolean;
        /** Turns Phoenix's mic test loopback on or off. False where it can't run, as on Linux. */
        setMicLoopback?(enabled: boolean): boolean;
        /** Whether streamer mode is on, null before the account is ready. */
        streamerMode?(): boolean | null;
        /** Turns streamer mode on or off the way Phoenix's settings toggle does. */
        setStreamerMode?(enabled: boolean): boolean;
        /** Adds, replaces or with null removes your activity under `id`. It goes out with Phoenix's own activities in
         * every presence update. */
        setLocalActivity?(id: string, activity: Record<string, any> | null): boolean;
        isLocalActivity?(activity: Record<string, any>): boolean;
        /** Rounds relative times like "3 days ago" down instead of to the nearest unit. */
        setRelativeTimeFloor?(enabled: boolean): boolean;
        /** Your own self mute and self deafen settings, null before Phoenix has a voice client. `equicord.gateway.on`
         * gets `equicord:self-voice-state` with the same object when either changes. */
        openFavorites?(): boolean;
        openGoLive?(channelId: string): boolean;
        selfVoiceState?(): { mute: boolean; deaf: boolean } | null;
        /** Toggles self mute or self deafen the way Phoenix's keybinds do. False when it can't. */
        toggleSelfMute?(): boolean;
        toggleSelfDeaf?(): boolean;
        disconnectVoice?(): boolean;
        selectVoiceChannel?(channelId: string): boolean;
        stopStream?(channelId: string): boolean;
        setPartyMode?(enabled: boolean | null, intensity: number | null): boolean;
        /** Windows x64. Channel ids of calls ringing this account, from observed CALL_CREATE and CALL_UPDATE. */
        incomingCalls?(): string[];
        /** Windows x64. Queue the incoming call card's own Join (voice only) or Dismiss for a call ringing this
         * account. False when that channel is not ringing it or the native action is missing. */
        acceptIncomingCall?(channelId: string): boolean;
        dismissIncomingCall?(channelId: string): boolean;
        /** Draws each user's banner behind their member list row, keyed by user id. Null takes them away. */
        setMemberBanners?(banners: Record<string, string> | null): boolean;
        setEditUserBanners?(banners: Record<string, string> | null): boolean;
        setEditUserImages?(images: Record<string, { avatar?: string; banner?: string; decoration?: string; preferServer?: boolean }> | null): boolean;
        setMemberDecorations?(decorations: Record<string, string | null> | null): boolean;
        hasNativeChannelTabs?(): boolean;
        hasNativeIdleTimeout?(): boolean;
        setCopyFileContents?(enabled: boolean): boolean;
        setCursorBuddyOffset?(x: number, y: number): boolean;
        hasClipExperiments?(): boolean;
        setCustomUserColors?(colors: Record<string, string>): boolean;
        getMentionColor?(userId: string, inGuild: boolean, hasRoleColor: boolean): string | null;
        setIrcColors?(settings: { seed: string; saturation: number; lightness: number; dmsOnly: boolean; keepRoles: boolean; members: boolean; me?: string } | null): boolean;
        setEditUserColors?(colors: Record<string, { color: string; overrideRoleColor?: boolean }> | null): boolean;
        /** Takes the answer of USRBG's `/users` as text. Null clears the shared profile and member list cache. */
        setUsrbgBanners?(list: string | null): boolean;
        setContentWarnings?(words: readonly string[] | null, click: boolean): boolean;
        setUserAvatars?(urls: Record<string, string> | null): boolean;
        cacheMentionUser?(user: Record<string, unknown>, badges: Record<string, string>[]): void;
        usrbgBanner?(userId: string): string | undefined;
        /** The banner hashes of the profiles the current account has cached, keyed by user id. */
        profileBanners?(): Record<string, { banner: string; fetchedAt: number; }>;
        listPluginSettings?(): Record<string, string[]>;
        openEquicordSettings?(title: string): boolean;
        openAccountStanding?(): boolean;
        openSettingsFolder?(): void;
        checkForUpdates?(): void;
        getDebugInfo?(): {
            equicordVersion: string;
            buildTimestamp?: number | null;
            debugBuild?: boolean;
            buildChannel: string | null;
            clientVersion: string | null;
            buildId: string | null;
            gitHash: string;
            os: string;
            arch: string;
            exe: string;
            totalPlugins: number;
            enabledCount: number;
            enabledPlugins: string[];
            userplugins: string[];
            extensionCounts: Record<string, number>;
            badgeCount: number;
            noticeCount: number;
            styleCount: number;
            commandCount: number;
            summary: string;
        };
        /** Restarts Phoenix the way the Restart buttons in Equicord's settings do. */
        relaunch?(): void;
    }

    type DataStoreKey = string | number | Date | DataStoreKey[];

    interface DataStoreHandle {
        get<T = any>(key: DataStoreKey, customStore?: DataStoreHandle): Promise<T | undefined>;
        set(key: DataStoreKey, value: any, customStore?: DataStoreHandle): Promise<void>;
        getMany<T = any>(keys: DataStoreKey[], customStore?: DataStoreHandle): Promise<(T | undefined)[]>;
        setMany(entries: [DataStoreKey, any][], customStore?: DataStoreHandle): Promise<void>;
        update<T = any>(key: DataStoreKey, updater: (oldValue: T | undefined) => T | Promise<T>, customStore?: DataStoreHandle): Promise<void>;
        del(key: DataStoreKey, customStore?: DataStoreHandle): Promise<void>;
        delMany(keys: DataStoreKey[], customStore?: DataStoreHandle): Promise<void>;
        clear(customStore?: DataStoreHandle): Promise<void>;
        keys<K extends DataStoreKey = string>(customStore?: DataStoreHandle): Promise<K[]>;
        values<T = any>(customStore?: DataStoreHandle): Promise<T[]>;
        entries<T = any, K extends DataStoreKey = string>(customStore?: DataStoreHandle): Promise<[K, T][]>;
    }

    interface NotificationData {
        title?: string;
        body?: string;
        icon?: string;
        image?: string;
        color?: string;
        noPersist?: boolean;
        permanent?: boolean;
        dismissOnClick?: boolean;
        /** Stacks the card in a screen corner beside other toasts instead of the queue. Never a desktop notification. */
        toast?: NotificationToast;
        onClick?(): void;
        onContextMenu?(): void;
        /** Not called for desktop notifications. */
        onClose?(): void;
    }

    interface NotificationToast {
        /** Default "bottom-left". */
        position?: "top-left" | "top-right" | "bottom-left" | "bottom-center" | "bottom-right";
        /** 0 to 1, default 1. */
        opacity?: number;
        /** Milliseconds, 0 keeps it open. Default the notification timeout setting. */
        timeout?: number;
        /** Most toasts in this corner, the oldest close first. Default 3. */
        limit?: number;
    }

    interface NotificationLogEntry {
        readonly id: string;
        readonly title: string;
        readonly body: string;
        readonly timestamp: number;
        readonly icon?: string;
        readonly image?: string;
        readonly color?: string;
    }

    interface BadgeMouseEvent {
        readonly type: "click" | "contextmenu";
        readonly clientX: number;
        readonly clientY: number;
        readonly button: number;
        readonly detail: number;
        readonly ctrlKey: boolean;
        readonly altKey: boolean;
        readonly shiftKey: boolean;
        readonly metaKey: boolean;
        preventDefault(): void;
        stopPropagation(): void;
    }

    interface BadgeUserArgs {
        userId: string;
        guildId: string;
    }

    interface ProfileBadge {
        id: string;
        /** The tooltip. */
        description?: string;
        iconSrc?: string;
        link?: string;
        position?: 0 | 1;
        key?: string;
        name?: string;
        detail?: string;
        infoLabel?: string;
        largeIconSrc?: string;
        /** ISO date. */
        obtainedAt?: string;
        rarity?: 1 | 2 | 3 | 5;
        style?: "round";
        contextMenu?: "copy";
        onClick?(event: BadgeMouseEvent, props: ProfileBadge & BadgeUserArgs): void;
        onContextMenu?(event: BadgeMouseEvent, props: ProfileBadge & BadgeUserArgs): void;
        shouldShow?(args: BadgeUserArgs): boolean;
        /** Returns the badges to show instead of this one. */
        getBadges?(args: BadgeUserArgs): ProfileBadge[];
        readonly owner?: string;
        readonly source?: string;
    }

    interface GuildFolder {
        /** Missing for a standalone server in the rail. */
        folderId?: string;
        guildIds: string[];
        name?: string;
        color?: number;
    }

    interface DmListSection {
        /** Stable within this plugin. IDs and labels are limited to 128 characters. */
        id: string;
        label: string;
        /** Optional heading and chevron color. Accepts a Phoenix theme token or six- or eight-digit hex. */
        color?: `theme:${string}` | `#${string}`;
        /** "remaining" groups unclaimed DMs after all owners' explicit sections, in native order.
         * Only one section across all plugins may use "remaining". */
        channels: readonly string[] | "remaining";
        /** Explicit IDs follow the supplied order by default. Use "native" to follow the client. */
        order?: "custom" | "native";
        /** Keep the selected DM visible when collapsed. Hidden rows always stay hidden. */
        keepSelected?: boolean;
        /** Regular and unread shortcuts follow visible rows by default. "expandedOnly" skips the whole
         * collapsed section, even the selected DM. "always" keeps its DMs in keyboard order when
         * collapsed. Explicitly hidden DMs never participate. */
        keyboardNavigation?: "visible" | "expandedOnly" | "always";
        /** Keep an editable heading for an explicitly empty channel array. Unavailable or hidden rows stay hidden. */
        showWhenEmpty?: boolean;
        collapsed?: boolean;
        /** Publish the new state with setDmListOrder. Omit to make a static heading. */
        onToggle?(collapsed: boolean): void;
        /** Right-click the heading to open a menu via equicord.ui.contextMenus.open. */
        onContextMenu?(event: Pick<SurfacePointerEvent, "clientX" | "clientY">): void;
    }

    interface ChannelListSection {
        /** Stable within this plugin. */
        id: string;
        label: string;
        /** Optional heading and chevron color. Accepts a Phoenix theme token or six- or eight-digit hex. */
        color?: `theme:${string}` | `#${string}`;
        /** Existing channel IDs belonging to the same native category. */
        channels: readonly string[];
        collapsed?: boolean;
        /** Publish the new state with setChannelListOrder. Omit to make a static heading. */
        onToggle?(collapsed: boolean): void;
        /** Right-click the heading to open a menu via equicord.ui.contextMenus.open. */
        onContextMenu?(event: Pick<SurfacePointerEvent, "clientX" | "clientY">): void;
    }

    interface ChannelListOrder {
        /** Custom headings follow pinned children within their category. */
        sections?: readonly ChannelListSection[];
        /** Existing channel IDs sort within their native category. A category ID moves its
         * heading and children together within the same group. Earlier registrations win ties. */
        pinned?: readonly string[];
        /** A category ID hides the entire section. Hidden rows take precedence over any pin. */
        hidden?: readonly string[];
    }

    interface DmListOrder {
        /** Displayed after pins, in registration order. Up to 32 sections across all plugins.
         * The first owner to claim a channel keeps it even while collapsed. Hidden rows always win. */
        sections?: readonly DmListSection[];
        /** Existing private channel IDs in display order. First registration wins overlapping pins. */
        pinned?: readonly string[];
        /** Hiding a row takes precedence over any pin. This does not close the DM. */
        hidden?: readonly string[];
    }

    type UserMentionAvatar = { id: string; userId: string; } & (
        | { avatar: string; guildId?: string; }
        | { avatar: null; defaultIndex: number; guildId?: never; }
    );

    interface CodeBlockToken {
        /** Half-open UTF-16 range on grapheme boundaries within code. */
        start: number;
        end: number;
        /** Six-digit RGB colors. */
        color: `#${string}`;
        background?: `#${string}`;
        bold?: boolean;
        italic?: boolean;
        underline?: boolean;
        strikethrough?: boolean;
    }

    interface CodeBlockHighlight {
        id: string;
        channelId: string;
        messageId: string;
        /** Exact code without fences, up to 16 KiB of UTF-8. */
        code: string;
        /** Exact fence language. Use an empty string for bare fences or omit for any language. */
        language?: string;
        /** One to 1024 sorted, nonempty, non-overlapping ranges. */
        tokens: readonly CodeBlockToken[];
    }

    type InlineTextStyle = {
        id: string;
        channelId: string;
        messageId: string;
        /** Case-sensitive literal, up to 128 UTF-8 bytes. */
        text: string;
    } & (
        | { color: UserMentionStyle["color"]; background?: UserMentionStyle["color"]; }
        | { color?: UserMentionStyle["color"]; background: UserMentionStyle["color"]; }
    );

    interface UserMentionStyle {
        id: string;
        userId: string;
        /** Apply in this guild's message rows only. Scoped colors clear on account change. */
        guildId?: string;
        /** A Phoenix theme token or a six- or eight-digit hex color. */
        color: `theme:${string}` | `#${string}`;
    }

    interface MarkdownTable {
        id: string;
        channelId: string;
        messageId: string;
        /** Exact message body. Each table needs a header, delimiter and plain data rows.
         * Separate tables and surrounding plain paragraphs with a blank line.
         * Escape a literal pipe in a cell with a single backslash. */
        source: string;
        /** Zero-based header lines of the tables to render. Omit for all tables.
         * A supplied list must be nonempty and contain distinct table starts.
         * Other tables keep their original message text. */
        startLines?: readonly number[];
    }

    interface InlineEmoji {
        id: string;
        /** Same punctuation constraints as MarkdownSyntax. The exact marker is open + name + close. */
        open: string;
        close: string;
        /** 2 to 32 ASCII letters, digits or underscores. */
        name: string;
        emojiId: string;
        animated?: boolean;
    }

    interface MarkdownSyntax {
        id: string;
        /** 2 to 8 ASCII punctuation characters. Cannot start with a character that begins native
         * inline Markdown (`*`, `_`, `~`, `|`, a backtick, `:`, a backslash, `[`), or with `<`
         * followed by one of `@#:/&!`. */
        open: string;
        /** 2 to 8 ASCII punctuation characters. */
        close: string;
        /** The native styled span the text renders as. */
        style: "bold" | "italic" | "underline" | "strikethrough" | "spoiler";
    }

    interface MarkdownBody {
        id: string;
        channelId: string;
        messageId: string;
        /** Markdown shown as the body of this rendered message, in place of its own text.
         * 1 to 16384 bytes without control characters other than line breaks and tabs. */
        source: string;
    }

    interface ChannelListDecoratorProps {
        type: "channel";
        channelId: string;
        /** Available once Phoenix has supplied the channel to the store. */
        guildId?: string;
        channel?: Record<string, any>;
    }

    type ListDecorationIcon =
        | { typingDots: true; icon?: never }
        | { typingDots?: false; icon?: string };
    type ChannelListDecoration = Omit<MemberListDecoration, "belowName" | "colorDmName" | "icon"> & ListDecorationIcon & {
        /** Replace a plain channel glyph on Windows x64. The first provider wins.
         * Native warning, access, spoiler, and custom glyphs keep their original appearance.
         * This is visual only. The native label and action remain in place.
         * Tooltip and click handlers apply to trailing accessories. */
        leadingIcon?: `icons/${string}.svg`;
    };
    type ChannelListDecoratorFactory = (props: ChannelListDecoratorProps) => ChannelListDecoration | readonly (ChannelListDecoration | null | undefined | false)[] | null | undefined | false;

    interface DecoratorProps {
        type: "guild" | "dm" | "voice";
        /** Present for DMs and group DMs, even before channel metadata arrives. */
        channelId?: string;
        /** Missing in a group DM's list item. Only has an id when the user is not known yet. */
        user?: any;
        /** only present when this is a DM list item */
        channel?: any;
        /** only present when this is a guild list item */
        isOwner?: boolean;
        /** The server of a guild list item, missing in a group DM's member list. */
        guildId?: string;
    }

    interface MemberListDecoration {
        belowName?: boolean;
        inline?: { text: string; bold?: boolean; emoji?: string }[];
        showActivityIcons?: boolean;
        /** Apply this decoration's CSS foreground to the native DM name as well. */
        colorDmName?: boolean;
        /** One of Phoenix's icon paths, e.g. "icons/GameController.svg", or an https URL. */
        icon?: string;
        /** Width of the icon, 8 to 24. Default: 16. */
        size?: number;
        text?: string;
        /** A CSS color, or "default", "brand", "danger", "positive" or "muted" (the default). */
        color?: string;
        /** Makes it a pill of this color. */
        background?: string;
        tooltip?: string;
        onClick?(detail: number): void;
    }

    type MemberListDecoratorFactory = (props: DecoratorProps) => MemberListDecoration | readonly (MemberListDecoration | null | undefined | false)[] | null | undefined | false;
    interface DmListDecoratorProps extends DecoratorProps {
        type: "dm";
        channelId: string;
    }
    type DmListDecoration = Omit<MemberListDecoration, "icon"> & ListDecorationIcon;
    type DmListDecoratorFactory = (props: DmListDecoratorProps) => DmListDecoration | readonly (DmListDecoration | null | undefined | false)[] | null | undefined | false;

    interface CloudStatus {
        readonly authenticated: boolean;
        readonly settingsSync: boolean;
        readonly direction: string;
        readonly url: string;
        readonly busy: boolean;
    }

    interface OutboundGatewayFrame {
        readonly op: number;
        readonly name: string;
        d: any;
    }

    interface UiExtensionEntry {
        readonly hidden: boolean;
        readonly slot: string;
        readonly target: string;
        readonly id: string;
        readonly owner: string;
        readonly meta: Record<string, any>;
    }

    interface UiClickEvent {
        slot: string;
        detail?: number;
        owner: string;
        id: string;
        pointer?: Pick<SurfacePointerEvent, "clientX" | "clientY">;
        label?: string;
        target?: string;
        action?: string;
        value?: string;
        /** The menu item that was clicked. */
        item?: string;
        folderId?: string;
        folderColor?: number;
        messageId?: string;
        channelId?: string;
        guildId?: string;
        /** Signed decimal ID of the folder whose rail badge was clicked. */
        folderId?: string;
        userId?: string;
        /** Set on clicks of context menu rows, chat bar buttons and message buttons. Always false off Windows for now. */
        shiftKey?: boolean;
        ctrlKey?: boolean;
        altKey?: boolean;
        metaKey?: boolean;
    }

    interface UiSlotMeta {
        label?: string;
        text?: string;
        tooltip?: string;
        /** Real bundled Phoenix icon path, e.g. "icons/GameController.svg". */
        icon?: string;
        /** Visual active/toggled state for icon buttons and labeled buttons. */
        active?: boolean;
        /** Semantic Discord tint: "default", "brand", "danger", "positive", or "muted". */
        color?: "default" | "brand" | "danger" | "positive" | "muted" | string;
        /** Force rendering label text alongside the icon in icon-only toolbar slots. */
        showLabel?: boolean;
        /** Force rendering icon-only in text-oriented slots (message_decoration, message_accessory, member_list, profile_section). */
        iconOnly?: boolean;
        /** Context-menu danger styling shorthand (equivalent to color: "danger"). */
        danger?: boolean;
        /** headerBar: the title bar ("headerbar", the default) or the channel toolbar ("channeltoolbar"). */
        location?: "friendstoolbar" | "dmheader" | "headerbar" | "channeltoolbar" | "sidebartoolbar" | "roles";
        /** chatBox: only the main chat ("main"), the main chat and the thread sidebar ("any"), or the box a message is edited in ("edit"), where clicks carry channelId and messageId. Every composer when unset. */
        chat?: "main" | "any" | "edit";
        /** A native microphone button. A user click runs Phoenix's own recording command. Phoenix owns preview and send. */
        nativeAction?: "record-voice-message";
        /** chatBox: with chat "edit", only while one of these messages is edited. */
        messageIds?: string[];
        channelId?: string;
        chatBarButtonWrapper?: { open: boolean; priority?: number; hideWhenDisabled?: boolean; };
        /** userArea: colors the icon like a muted button (redGlow) or in Discord's warning orange (orangeGlow). */
        redGlow?: boolean;
        orangeGlow?: boolean;
        disabled?: boolean;
        slash?: boolean;
        contextMenu?: boolean;
        auxClick?: boolean;
        /** serverList places tiles above, in or below the server list. Guild and folder badges use the target ID. Folder IDs are signed decimal strings on Windows x64. */
        position?: "above" | "in" | "below" | "home" | "guild" | "folder" | "folderSidebar";
        /** serverList, Windows x64. With position "home", replace the stock Home glyph with native animated dots. Preserves Home navigation, badges and custom client images. Excludes icon, imageUrl and node. */
        typingDots?: boolean;
        /** Hide the targeted guild. On Windows x64 a nonempty folder disappears when all its loaded members are hidden. */
        hideGuild?: boolean;
        /** With position "folder" and a signed decimal folder target, hide its entire row and sidebar contents on Windows x64. */
        hideFolder?: boolean;
        /** serverList: higher comes first. */
        priority?: number;
        /** serverList defaults to 20px. Folder images default to 40px and are clipped to the native face. */
        iconSize?: number;
        /** serverList: a count, or text, in a pill over the icon's corner. */
        badge?: number | string;
        badgeColor?: string;
        badgeTextColor?: string;
        /** serverList: the pill left of the icon, full height when selected, a dot when unread. */
        selected?: boolean;
        unread?: boolean;
        /** serverList: defaults to true. */
        showPill?: boolean;
        /** serverList: does nothing, Phoenix's own icons do not move when pressed. */
        nudgeOnClick?: boolean;
        /** serverList uses an HTTPS image for the icon. Folder images yield to native live media indicators. */
        imageUrl?: string;
        node?: UiNode;
        /** headerBar: a panel drawn under the button until it is set to null. Its controls click like the button with their action. */
        popout?: UiNode | null;
        onClick?: (event: UiClickEvent) => void;
        onContextMenu?: (event: UiClickEvent) => void;
        /** serverList: the press, before the click. */
        onMouseDown?: (event: UiClickEvent) => void;
        /** serverList. */
        onMouseEnter?: (event: UiClickEvent) => void;
        onMouseLeave?: (event: UiClickEvent) => void;
        /** chatBox: a middle click. */
        onAuxClick?: (event: UiClickEvent) => void;
        showAction?: string;
        onAction?: (event: UiClickEvent & { action?: string }) => void;
        [k: string]: any;
    }

    interface UiMenuItem {
        id: string;
        label: string;
        children?: UiMenuItem[];
        editRole?: { guildId: string; roleId: string; };
        icon?: string;
        danger?: boolean;
        /** Makes it a checkbox item. Clicking one keeps the menu open. */
        checked?: boolean;
        disabled?: boolean;
        dontCloseOnAction?: boolean;
        popout?: () => UiNode | Promise<UiNode>;
        action?: (event: UiClickEvent) => void;
    }

    interface UiSlotRegistry {
        add(id: string, meta?: UiSlotMeta, target?: string): () => void;
        update(id: string, patch: Omit<UiSlotMeta, "onClick">, target?: string): boolean;
        remove(id: string, target?: string): boolean;
        list(target?: string): UiExtensionEntry[];
        /** userArea, headerBar and serverList: opens a menu at the button. A function is asked again after a click that keeps the menu open. */
        openMenu(id: string, items: UiMenuItem[] | (() => UiMenuItem[]), target?: string): boolean;
    }

    type ExpressionMediaKind = "emoji" | "sticker" | "gif";

    interface ExpressionPickerOptions {
        /** Limit the gallery to one media kind and hide the category filters. */
        mediaKind?: ExpressionMediaKind;
        /** Shown once above a mixed gallery. With mediaKind, names that one section. */
        heading?: string;
        /** Localized names shared by category filters and section headings. */
        categoryLabels?: Partial<Record<ExpressionMediaKind, string>>;
        /** Localized text shown inside each empty section. */
        emptyLabel?: string;
        /** Localized prompt shown when all categories are unchecked. */
        filterPrompt?: string;
    }

    interface ExpressionPickerRegistry extends UiSlotRegistry {
        /** Use the channel ID as the target to show the source only in that channel's main or sidebar picker. Omit for all channels. */
        add(id: string, meta?: UiSlotMeta & ExpressionPickerOptions, target?: string): () => void;
        update(id: string, patch: Omit<UiSlotMeta, "onClick"> & ExpressionPickerOptions, target?: string): boolean;
    }

    type GifPickerProvider = "tenor" | "giphy" | "klipy";

    interface GifPickerLabels {
        /** {providers} expands to the selected provider names. */
        search?: string;
        /** {count} expands to the number selected when the button cannot show a single provider name. */
        providerCount?: string;
        favorites?: string;
        trending?: string;
        browse?: string;
        searchUnavailable?: string;
        loading?: string;
        rateLimited?: string;
        error?: string;
        empty?: string;
    }

    interface GifPickerOptions {
        providers?: readonly GifPickerProvider[];
        mode?: "home" | "loading" | "results" | "empty" | "error" | "rate-limited";
        /** Change this nonnegative integer to start a new search at the top. */
        request?: number;
        /** The first 50 categories use name as the search term and label as optional localized text. */
        categories?: readonly { name: string; label?: string; src?: string }[];
        trendingPreview?: string;
        /** Each pick returns the displayed item's id as event.value. Preview URLs must use HTTPS. */
        items?: readonly { id: string; provider: GifPickerProvider | "favorite"; preview?: string; width?: number; height?: number }[];
        /** Up to five suggestions appear after the results. */
        suggestions?: readonly string[];
        /** Supply localized text at registration and update it when the locale changes. */
        labels?: GifPickerLabels;
    }

    interface GifPickerRegistry extends UiSlotRegistry {
        /** On Windows x64 the first visible registration for the open composer's channel takes precedence over global registrations. */
        add(id: string, meta?: UiSlotMeta & GifPickerOptions, target?: string): () => void;
        update(id: string, patch: Omit<UiSlotMeta, "onClick"> & GifPickerOptions, target?: string): boolean;
    }

    type NoticeColor = "DEFAULT" | "NEUTRAL" | "BRAND" | "WARNING" | "DANGER" | "INFO" | "STREAMER_MODE" | "CUSTOM" | "SPOTIFY" | "PREMIUM_TIER_0" | "PREMIUM_TIER_1" | "PREMIUM_TIER_2";

    interface NoticeCallbackArgs {
        readonly event: { readonly id: string; readonly owner: string; readonly color: string; };
        dismiss(): void;
    }

    interface MessageAccessoryProps {
        readonly channelId: string;
        readonly messageId: string;
        readonly message: Readonly<{ id: string; channel_id: string; [key: string]: any }>;
        readonly channel?: Readonly<Record<string, any>>;
    }

    type MessageAccessoryResult = UiNode | readonly UiNode[] | { type: "hide_message" } | { type: "content_warning"; onClick: boolean } | string | number | boolean | null | undefined;
    type MessageAccessoryFactory = (props: MessageAccessoryProps, show: (node: MessageAccessoryResult) => void) => MessageAccessoryResult | Promise<MessageAccessoryResult>;

    interface MessageAccessoryRegistry extends UiSlotRegistry {
        refresh(messageId?: string): void;
        /**
         * `position: "header"` draws icon-only or button-only accessories in the message header next to the
         * timestamp instead of on their own line below the text. Rows without a header keep them below the text.
         */
        addMessageAccessory(id: string, render: MessageAccessoryFactory, position?: number | "beforeMessage" | "afterMessage" | "header", onAction?: UiSlotMeta["onAction"]): void;
        removeMessageAccessory(id: string): void;
    }

    interface MessageDecorationProps {
        readonly author: Readonly<{ nick: string; iconRoleId: string; guildMemberAvatar: string; colorRoleName: string; colorString: string }>;
        readonly channel?: Readonly<Record<string, any>>;
        /** Always false. */
        readonly compact: boolean;
        readonly decorations: readonly [null, readonly UiNode[]];
        readonly message: Readonly<{ id: string; channel_id: string; [key: string]: any }>;
    }

    type MessageDecorationFactory = (props: MessageDecorationProps) => UiNode | readonly UiNode[] | string | number | boolean | null | undefined;

    interface MessageDecorationRegistry extends UiSlotRegistry {
        addMessageDecoration(id: string, render: MessageDecorationFactory): void;
        removeMessageDecoration(id: string): boolean;
        /** Asks again for the messages of a user, or for all of them, when what a decoration reads has changed. */
        refresh(userId?: string): void;
    }

    interface MessagePopoverButtonItem {
        label: string;
        /** A bundled icon path, such as "icons/Language.svg". */
        icon?: string;
        ariaLabel?: string;
        dangerous?: boolean;
        disabled?: boolean;
        separator?: boolean;
        tooltipText?: string;
        onClick?: (event: UiClickEvent) => void;
        onContextMenu?: (event: UiClickEvent) => void;
        onTooltipShow?: () => void;
        onTooltipHide?: () => void;
        [key: string]: any;
    }

    type MessagePopoverButtonFactory = (message: Readonly<{ id: string; channel_id: string; [key: string]: any }>) => MessagePopoverButtonItem | null | undefined;

    interface MessagePopoverRegistry extends UiSlotRegistry {
        /** icon is shown in the plugin UI elements list. */
        addMessagePopoverButton(id: string, render: MessagePopoverButtonFactory, icon?: string, requiresMessage?: boolean): void;
        removeMessagePopoverButton(id: string): boolean;
    }

    interface NicknameIconProps {
        readonly userId: string;
    }

    type NicknameIcon = UiNode | readonly NicknameIcon[] | string | number | boolean | null | undefined;
    type NicknameIconFactory = (props: NicknameIconProps) => NicknameIcon | Promise<NicknameIcon>;

    /** Returns the button, or null to hide it. Called when added and again at most once a second while the bar is drawn. */
    type HeaderBarButtonFactory = () => UiSlotMeta | null | undefined;

    interface HeaderBarButtonData {
        render: HeaderBarButtonFactory;
        icon?: string;
        priority?: number;
        location?: "friendstoolbar" | "dmheader" | "headerbar" | "channeltoolbar";
    }

    interface HeaderBarRegistry extends UiSlotRegistry {
        /** Lower priorities come first. Takes the meta of a static button in place of a factory too. */
        addHeaderBarButton(id: string, render: HeaderBarButtonFactory | UiSlotMeta, priority?: number): () => void;
        addChannelToolbarButton(id: string, render: HeaderBarButtonFactory | UiSlotMeta, priority?: number): () => void;
    }

    interface NicknameIconRegistry extends UiSlotRegistry {
        /** Higher priorities render first. The default is zero. */
        addNicknameIcon(id: string, render: NicknameIconFactory, priority?: number): void;
        removeNicknameIcon(id: string): boolean;
    }

    interface ProfileSectionProps {
        readonly userId: string;
        readonly isSideBar: boolean;
        readonly isModal: boolean;
    }

    type ProfileSection = UiNode | readonly ProfileSection[] | string | number | boolean | null | undefined;
    type ProfileSectionFactory = (props: ProfileSectionProps) => ProfileSection | Promise<ProfileSection>;

    interface ProfileDraft {
        readonly userId: string;
        readonly guildId?: string;
        /** The global display name or the server nickname in a server profile. */
        readonly displayName: string;
        readonly pronouns: string;
        readonly bio: string;
    }

    interface ProfileSectionRegistry extends UiSlotRegistry {
        refresh(userId: string, id?: string): void;
        /** Higher priorities render first. The default is zero. */
        addProfileSection(id: string, render: ProfileSectionFactory, priority?: number, includeModal?: boolean): void;
        addProfileSection(id: string, meta?: UiSlotMeta, target?: string): () => void;
        removeProfileSection(id: string, target?: string): boolean;
    }

    interface ProfileTabProps extends ProfileSectionProps {
        readonly user: Record<string, any> & { readonly id: string; };
        readonly isSelected: boolean;
    }

    type ProfileTabVisibility = (props: ProfileTabProps) => boolean | Promise<boolean>;
    type ProfileTabResult = ProfileSection | { label: string; content: ProfileSection; };
    type ProfileTabFactory = (props: ProfileTabProps) => ProfileTabResult | Promise<ProfileTabResult>;

    interface ProfileTabRegistry {
        open(userId: string, id?: string): boolean;
        refresh(userId: string, id?: string): void;
        addProfileTab(id: string, label: string, render: ProfileTabFactory, priority?: number, isVisible?: ProfileTabVisibility): void;
        removeProfileTab(id: string): boolean;
    }

    interface ProfileCollectionProps {
        readonly user: Record<string, any> & { readonly id: string; };
        readonly isSideBar: boolean;
    }

    type ProfileCollectionFactory = (props: ProfileCollectionProps) => ProfileSection | Promise<ProfileSection>;

    interface ProfileCollectionRegistry {
        /** Higher priorities render first. The default is zero. */
        addProfileCollection(id: string, render: ProfileCollectionFactory, priority?: number): void;
        removeProfileCollection(id: string): boolean;
    }

    interface AppNotice {
        readonly id: string;
        readonly owner: string;
        readonly color: string;
        readonly message: string;
        readonly buttonText: string;
    }

    interface PluginStylesheet {
        readonly owner: string;
        readonly id: string;
        readonly css: string;
        readonly enabled: boolean;
    }
}

declare const equicord: {
    readonly name: string;
    readonly manifest: Equicord.Manifest;
    readonly OptionType: {
        readonly STRING: "string";
        readonly NUMBER: "number";
        readonly BIGINT: "bigint";
        readonly BOOLEAN: "boolean";
        readonly SELECT: "select";
        readonly SLIDER: "slider";
        readonly CUSTOM: "custom";
        readonly COMPONENT: "component";
    };
    openSettingsTab(): boolean;
    refreshSettingsTab(): void;
    iconNames(): string[];
    definePlugin(plugin: Equicord.Plugin): void;
    definePluginSettings<const D extends Equicord.Options>(def: D, checks?: Equicord.SettingsChecks<D>): Equicord.Settings<D>;
    /** Equicord's @api/Settings: every setting, like Settings.plugins.NoTrack.enabled. */
    readonly Settings: any;
    /** Like Settings, but what is written is saved without telling listeners. */
    readonly PlainSettings: any;
    readonly SettingsStore: Equicord.SettingsStore;
    migratePluginSettings(name: string, ...oldNames: string[]): void;
    migrateSettingFromStorage(key: string, storageKey: string, accepts: (value: unknown) => boolean): void;
    migratePluginSetting(pluginName: string, newSetting: string, oldSetting: string): void;
    migratePluginToSettings(deleteOldSettings: boolean, newName: string, oldName: string, ...settingNames: string[]): void;
    migrateSettingToPlugin(newName: string, oldName: string, settingName: string): void;
    migrateSettingsFromPlugin(newPlugin: string, oldPlugin: string, ...settings: string[]): void;
    migrateOldSettingToNewPlugin(newPlugin: string, newSetting: string, oldPlugin: string, oldSetting: string): void;
    /** Equicord's @api/SettingsSync. The cloud calls also report what happened in a notification. */
    readonly settingsSync: {
        /** With cloud, an "all" backup without settings is taken too. */
        importSettings(data: string, type?: Equicord.BackupType, cloud?: boolean): Promise<void>;
        exportSettings(options?: { syncDataStore?: boolean; type?: Equicord.BackupType; minify?: boolean; }): Promise<string>;
        /** Asks where to save it. */
        downloadSettingsBackup(type?: Equicord.BackupType, options?: { minify?: boolean; }): Promise<void>;
        /** Asks for the file to import. */
        uploadSettingsBackup(type?: Equicord.BackupType, showToast?: boolean): Promise<void>;
        status(): Equicord.CloudStatus;
        getCloudUrl(): URL;
        /** Always true, the cloud is reached from Rust and no CSP applies. */
        checkCloudUrlCsp(): Promise<boolean>;
        /** Changes not yet pushed go up at the next start. */
        areLocalSettingsDirty(): boolean;
        markLocalSettingsDirty(): void;
        markLocalSettingsClean(): void;
        authorizeCloud(): Promise<void>;
        deauthorizeCloud(): Promise<void>;
        /** Only a manual push notifies that it worked. */
        putCloudSettings(manual?: boolean): Promise<void>;
        /** True when it applied something. Without force, only what is newer in the cloud is applied. */
        getCloudSettings(shouldNotify?: boolean, force?: boolean): Promise<boolean>;
        deleteCloudSettings(): Promise<void>;
        eraseAllCloudData(): Promise<void>;
        /** This account's cloud secret. */
        getAuthorization(): Promise<string | undefined>;
        /** The Authorization header for the cloud. */
        getCloudAuth(): Promise<string | undefined>;
        getCloudSyncDirection(): string;
        setCloudSyncDirection(direction: "push" | "pull" | "both" | "manual"): void;
        shouldCloudSync(direction: "push" | "pull"): boolean;
    };
    /** Equicord's @api/PluginManager. Plugins start and stop with their enabled setting. */
    readonly PluginManager: {
        readonly plugins: Readonly<Record<string, Equicord.PluginInfo>>;
        isPluginEnabled(name: string): boolean;
        isPluginRequired(name: string): boolean;
        pluginRequiresRestart(plugin: { requiresRestart?: boolean; }): boolean;
        /** Enables the plugin, false when it already runs. */
        startPlugin(plugin: string | { name: string; }): boolean;
        /** Disables the plugin, false when it is not running or required. */
        stopPlugin(plugin: string | { name: string; }): boolean;
        /** No plugin here has dependencies, so nothing is started. */
        startDependenciesRecursive(plugin: unknown): { restartNeeded: boolean; failures: string[]; };
        isSettingHidden(settings: Equicord.Settings<any>, setting: Equicord.Option): boolean;
        isSettingDisabled(settings: Equicord.Settings<any>, setting: Equicord.Option): boolean;
        hasAnyVisibleSettings(plugin: { settings?: Equicord.Settings<any>; }): boolean;
    };
    readonly log: {
        info(...args: unknown[]): void;
        warn(...args: unknown[]): void;
        error(...args: unknown[]): void;
    };
    readonly storage: {
        get<T = any>(key: string, fallback?: T): T;
        set(key: string, value: Equicord.Json): void;
        delete(key: string): void;
    };
    /** Persistent file-backed key-value store matching Equicord's @api/DataStore. */
    readonly dataStore: Equicord.DataStoreHandle & {
        createStore(dbName: string, storeName: string): Equicord.DataStoreHandle;
    };
    /** Rich notifications with persistent Notification Log. */
    readonly notifications: {
        show(data: string | Equicord.NotificationData): void;
        openLog(): void;
        getLog(): Equicord.NotificationLogEntry[];
        delete(id: string): boolean;
        clear(): void;
    };
    /** Profile badge registry (donor, contributor, and plugin badges). */
    readonly badges: {
        readonly BadgePosition: { readonly START: 0; readonly END: 1; };
        readonly BadgeRarity: { readonly COMMON: 1; readonly RARE: 2; readonly EPIC: 3; readonly MYTHIC: 5; };
        addProfileBadge(badge: Equicord.ProfileBadge): void;
        removeProfileBadge(badge: Equicord.ProfileBadge): boolean;
        /** The badges a profile shows, in their order. Badges with shouldShow or getBadges are there once their plugin answered. */
        get(userId: string, guildId?: string): Equicord.ProfileBadge[];
        list(): Equicord.ProfileBadge[];
    };
    /** Order only the native DM sidebar on Windows x64. */
    readonly dmList: {
        /** Replace this plugin's order. Throws if unavailable or given invalid, repeated or more than 1024 IDs. */
        setDmListOrder(order: Equicord.DmListOrder): void;
        /** Also cleared on plugin unload and account change. */
        clearDmListOrder(): void;
    };
    /** Native guild channel rows on Windows x64. Registration throws if the row hook is unavailable. */
    readonly channelListDecorators: {
        /** Replaces this plugin's priorities on Windows x64. Up to 1024 distinct channel IDs. */
        setChannelListOrder(order: Equicord.ChannelListOrder): void;
        clearChannelListOrder(): void;
        addChannelListDecorator(identifier: string, render: Equicord.ChannelListDecoratorFactory): void;
        removeChannelListDecorator(identifier: string): void;
        /** Request fresh decorations for one previously rendered channel or all retained channel rows. */
        refresh(channelId?: string): void;
    };
    /** Equicord's @api/MemberListDecorators: icons and text after names in member lists and the DM list. */
    readonly memberListDecorators: {
        /** DM rows also support the native animated typing dots on Windows x64. */
        addMemberListDecorator(identifier: string, render: Equicord.DmListDecoratorFactory, onlyIn: "dms"): void;
        /** render is asked when a row shows, at most once a second for each row, and its answer shows right after. A promise is ignored. */
        addMemberListDecorator(identifier: string, render: Equicord.MemberListDecoratorFactory, onlyIn?: "guilds" | "dms" | "voice"): void;
        removeMemberListDecorator(identifier: string): void;
        /** Refresh one previously requested private channel, including a group DM. */
        refreshDm(channelId: string): void;
        /** Asks again for the rows of a user, or for all of them, when what a decorator reads has changed. */
        refresh(userId?: string): void;
    };
    /** Unified generic UI extension points registry (context menus, message/chat/header/user-area slots). */
    readonly SurfaceClasses: {
        isAvailable(surface?: Equicord.SurfaceId): boolean;
        addSurfacePropsProvider(surface: Equicord.SurfaceId, provider: () => Equicord.SurfaceProvidedProps | undefined): () => void;
        notifySurfaceClassesChanged(surface: Equicord.SurfaceId): void;
        getSurfaceData(surface: Equicord.SurfaceId): Readonly<Record<string, string>>;
    };
    readonly log: {
        info(...args: unknown[]): void;
        warn(...args: unknown[]): void;
        error(...args: unknown[]): void;
    };
    readonly storage: {
        get<T = any>(key: string, fallback?: T): T;
        set(key: string, value: Equicord.Json): void;
        delete(key: string): void;
    };
    /** Rich notifications with persistent Notification Log. */
    readonly notifications: {
        show(data: string | Equicord.NotificationData): void;
        getLog(): Equicord.NotificationLogEntry[];
        delete(id: string): boolean;
        clear(): void;
    };
    /** Cloud sync status and manual triggers. */
    readonly cloud: {
        status(): Equicord.CloudStatus;
        push(): void;
        pull(): void;
    };
    /** Unified generic UI extension points registry (context menus, message/chat/header/user-area slots). */
    readonly ui: {
        readonly contextMenus: {
            add(navId: string, item: {
                id?: string;
                label: string;
                subtext?: string;
                icon?: string;
                color?: "danger" | `#${string}`;
                danger?: boolean;
                disabled?: boolean;
                checked?: boolean;
                radio?: boolean;
                after?: string | readonly string[];
                before?: string | readonly string[];
                separatorBefore?: boolean;
                requires?: "guild" | "channel" | "user" | "message" | "message-deleted" | "message-history" | "message-edits" | "message-diff";
                labelWhenDiffDisabled?: string;
                nativeIcon?: "history" | "eye";
                nativeAction?: "editRole";
                children?: readonly Equicord.ContextMenuChildItem[];
                onClick?: (event: Equicord.UiClickEvent) => void;
                /** Asked once each time the menu opens, on the JS thread while Phoenix waits up to 100 ms. Null hides the row. */
                render?: (context: Equicord.ContextMenuContext) => Equicord.ContextMenuPatch | null | undefined | false;
                [k: string]: any;
            }): () => void;
            update(navId: string, id: string, patch: {
                label?: string;
                subtext?: string;
                icon?: string;
                danger?: boolean;
                disabled?: boolean;
                checked?: boolean;
                children?: readonly Equicord.ContextMenuChildItem[];
                [k: string]: any;
            }): boolean;
            remove(navId: string, id: string): boolean;
            list(navId?: string): Equicord.UiExtensionEntry[];
            /** Opens a menu of your own at the pointer. A function is asked again after a click that keeps the menu open. */
            open(
                event: Pick<Equicord.SurfacePointerEvent, "clientX" | "clientY">,
                navId: string,
                items: Equicord.UiMenuItem[] | (() => Equicord.UiMenuItem[]),
            ): boolean;
            addPatch(navId: string | readonly string[], patch: Equicord.NavContextMenuPatchCallback): void;
            removePatch(navId: string, patch: Equicord.NavContextMenuPatchCallback): boolean;
            removePatch(navId: readonly string[], patch: Equicord.NavContextMenuPatchCallback): boolean[];
            addGlobalPatch(patch: Equicord.GlobalContextMenuPatchCallback): void;
            removeGlobalPatch(patch: Equicord.GlobalContextMenuPatchCallback): boolean;
            /** The group that holds a row with one of these ids, searching submenus too. */
            findGroupChildrenByChildId(
                id: string | readonly string[],
                children: readonly unknown[],
                matchSubstring?: boolean,
            ): Equicord.ContextMenuRow[] | null;
        };
        readonly messageDecorations: Equicord.MessageDecorationRegistry;
        readonly messageAccessories: Equicord.MessageAccessoryRegistry;
        readonly messagePopover: Equicord.MessagePopoverRegistry;
        /** Buttons in the native composer action row. */
        readonly chatBox: Equicord.UiSlotRegistry;
        readonly chatPanel: Equicord.UiSlotRegistry;
        readonly addFriend: Equicord.UiSlotRegistry;
        readonly inboxTabs: Equicord.UiSlotRegistry;
        readonly incomingCall: Equicord.UiSlotRegistry;
        readonly expressionPicker: Equicord.ExpressionPickerRegistry;
        readonly gifPicker: Equicord.GifPickerRegistry;
        /** @deprecated Use chatBox. */
        readonly chatButtons: Equicord.UiSlotRegistry;
        readonly codeBlocks: {
            /** Highlight matching native code blocks on Windows x64. Returns a disposer.
             * Up to 64 rules per plugin. Content and permission changes invalidate the rule. */
            addTokens(rule: Equicord.CodeBlockHighlight): () => void;
        };
        readonly inlineText: {
            /** Render a custom emoji in native text parsed after registration (Windows x64).
             * Shares the 16-rule limit with Markdown syntax. Returns a disposer. */
            addEmoji(rule: Equicord.InlineEmoji): () => void;
            /** Style plain text in one native message on Windows x64. Returns a disposer.
             * Up to 256 rules per plugin. Content and permission changes invalidate the rule. */
            addStyle(rule: Equicord.InlineTextStyle): () => void;
        };
        readonly markdown: {
            /** Use Phoenix's native Markdown table renderer on Windows x64. Each section must
             * match one complete native paragraph. Actions and stale sources stay unchanged.
             * The first visible owner wins. Up to 64 registrations per plugin. Returns a disposer. */
            addTable(rule: Equicord.MarkdownTable): () => void;
            /** Render `source` with Phoenix's own Markdown parser and chat renderer as the body of a
             * message row on Windows x64. Spoilers, mentions and links stay native. The row must
             * already be drawn. The first visible owner wins. Up to 64 registrations per plugin.
             * Throws where unavailable. Returns a disposer. */
            addBody(rule: Equicord.MarkdownBody): () => void;
            /** Parse `open`text`close` with Phoenix's own Markdown parser into one of its native
             * styled spans on Windows x64, in every surface that uses that parser. Native rules of a
             * lower order still win. Applies to content parsed after registration. Up to 16 rules per
             * plugin; the first visible owner of a delimiter wins. Throws where unavailable. Returns a disposer. */
            addSyntax(rule: Equicord.MarkdownSyntax): () => void;
        };
        readonly messageLinks: {
            /** Annotate a single native inline message link on Windows x64. No fetch.
             * Invalidated on content and permission changes. Returns the disposer. */
            addTooltip(rule: Equicord.MessageLinkTooltip): () => void;
        };
        readonly spoilers: {
            /** Reveal hidden native text and code spoilers on Windows x64. Defaults to the clicked message.
             * "chat" includes the other mounted rows in the clicked chat pane on mouse release.
             * The first visible exact match wins. Requires a modifier. Returns the disposer. */
            addRevealShortcut(shortcut: { id: string; scope?: "message" | "chat"; ctrlKey?: boolean; shiftKey?: boolean; altKey?: boolean }): () => void;
        };
        readonly roleMentions: {
            /** Show the rendering guild's cached role icons on Windows x64. Existing native dots and images take priority.
             * Returns a disposer. Throws when the native renderer is unavailable. */
            showIcons(id: string): () => void;
        };
        /** Native clickable user mentions on Windows x64. First visible style wins. */
        readonly userMentions: {
            /** Static native image before a mention on Windows x64. Use the Discord hash, or a default avatar index.
             * A matching guild rule takes priority. Up to 256 rules per plugin, cleared on account change. */
            addAvatar(rule: Equicord.UserMentionAvatar): () => void;
            /** Show a static avatar on resolved user mentions in the active main or sidebar chat input.
             * Independent of message avatars. A matching guild rule wins. Up to 256 rules per plugin,
             * cleared on account change. Returns a disposer. Throws when editor support is unavailable. */
            addInputAvatar(rule: Equicord.UserMentionAvatar): () => void;
            /** The first visible guild match takes priority over global styles.
             * Returns a disposer. Throws when the native renderer is unavailable. */
            add(style: Equicord.UserMentionStyle): () => void;
        };
        readonly userArea: Equicord.UiSlotRegistry;
        readonly overlay: {
            viewport(): { width: number; height: number; x: number; y: number } | null;
            draw(items: Equicord.OverlayItem[]): boolean;
        };
        readonly headerBar: Equicord.HeaderBarRegistry;
        readonly memberList: Equicord.UiSlotRegistry;
        readonly serverList: Equicord.UiSlotRegistry;
        readonly nicknameIcons: Equicord.NicknameIconRegistry;
        /** Adds a button beside the native profile theme controls on Windows x64.
         * Registration throws if unavailable. Banner-only and dimmed tiles have no buttons. */
        readonly profileTheme: {
            add(id: string, action: {
                label: string;
                priority?: number;
                /** Primary and accent RGB values displayed at the time of the click. */
                onClick(event: { themeColors: readonly [number, number] }): void;
            }): () => void;
        };
        /** Adds a native button under Bio in the signed-in user's editor on Windows x64.
         * Registration throws if unavailable. The click reads pending text without saving changes. */
        readonly profileDraft: {
            add(id: string, action: {
                label: string;
                priority?: number;
                onClick(event: Equicord.ProfileDraft): void;
            }): () => void;
            /** Stage one unsaved text field on a deliberate click. Return a string synchronously,
             * an empty string to clear, or undefined to cancel. Display names and pronouns allow
             * 32 and 40 UTF-16 units respectively. Bio uses the account's current limit and allows LF.
             * Surrounding whitespace and other control characters are rejected. Results expire
             * after two seconds or when the draft, action, editor or account changes. */
            addStage(id: string, action: {
                label: string;
                priority?: number;
                field: "displayName" | "pronouns" | "bio";
                onClick(event: Equicord.ProfileDraft): string | undefined;
            }): () => void;
        };
        readonly profileSections: Equicord.ProfileSectionRegistry;
        readonly profileTabs: Equicord.ProfileTabRegistry;
        readonly profileCollections: Equicord.ProfileCollectionRegistry;
        readonly modals: {
            alert(title: string | { title: string; body?: string; message?: string; }, body?: string): boolean;
            confirm(options: string | { title?: string; body?: string; message?: string; confirmText?: string; onConfirm?: (event: { id: number; owner: string; }) => void; }): { id: number; native: boolean; };
            open(options: {
                title?: string;
                size?: "sm" | "md" | "lg" | "xl";
                body: Equicord.UiNode;
                footer?: readonly Equicord.CustomModalFooterButton[];
                onAction?: (action: string, value?: string, pointer?: Pick<Equicord.SurfacePointerEvent, "clientX" | "clientY"> &
                    Partial<Pick<Equicord.SurfacePointerEvent, "ctrlKey" | "altKey" | "shiftKey" | "metaKey">>) => void;
                onClose?: () => void;
            }): Equicord.CustomModalHandle;
            open(options: string | { title?: string; body?: string; message?: string; confirmText?: string; onConfirm?: (event: { id: number; owner: string; }) => void; }): boolean | { id: number; native: boolean; };
        };
        list(slot?: string, target?: string): Equicord.UiExtensionEntry[];
        counts(): Record<string, number>;
        setHidden(slot: string, id: string, hidden: boolean, owner?: string): boolean;
    };
    /** Global app notice banner queue (@api/Notices). */
    readonly notices: {
        readonly NoticeColors: { readonly [K in Equicord.NoticeColor]: K; };
        /** The button calls callback, which has to dismiss the notice itself. Without one the button dismisses it. */
        show(notice: {
            id?: string;
            message: string;
            buttonText?: string;
            color?: Equicord.NoticeColor;
            callback?(args: Equicord.NoticeCallbackArgs): void;
        }): string;
        show(message: string, buttonText?: string, callback?: (args: Equicord.NoticeCallbackArgs) => void): string;
        pop(): Equicord.AppNotice | undefined;
        /** Without a notice it dismisses the current one. */
        dismiss(notice?: string | { id: string; }): boolean;
        current(): Equicord.AppNotice | undefined;
        list(): Equicord.AppNotice[];
    };
    /** QuickCSS, local themes, and plugin stylesheet registry (@api/Styles + @api/Themes). */
    readonly styles: {
        getQuickCss(): string;
        setQuickCss(css: string): void;
        listThemes(): string[];
        colorTokens(): string[];
        readTheme(name: string): string;
        writeTheme(name: string, css: string): void;
        deleteTheme(name: string): void;
        register(id: string, css: string): () => void;
        setEnabled(id: string, enabled: boolean): boolean;
        unregister(id: string): boolean;
        list(): Equicord.PluginStylesheet[];
        /** Fires when the applied themes may have changed. Returns an unsubscribe function. */
        onThemeChange(handler: () => void): () => void;
    };
    /** Shared live Discord client state hydrated once in Rust from Gateway events. */
    readonly stores: {
        me(): Record<string, any> | undefined;
        status(): { status: string; activities: any[]; };
        user(id: string): Record<string, any> | undefined;
        guild(id: string): Record<string, any> | undefined;
        guilds(): Record<string, any>[];
        guildSettings(): Record<string, any>[];
        /** Known settings for one available server. Missing fields have no observed value. */
        guildNotificationSettings(guildId: string): Equicord.GuildNotificationSettings | undefined;
        /** Checks timed mutes on this guild, channel and immediate parent. Undefined when the relevant state is unknown. */
        isChannelMuted(guildId: string, channelId: string): boolean | undefined;
        channel(id: string): Record<string, any> | undefined;
        /** Cached one-to-one DM only. Does not create a conversation or query the network. */
        dmChannelId(userId: string): string | undefined;
        /** The current account's thread membership, if supplied by Phoenix. */
        threadMember(id: string): boolean | undefined;
        channels(guildId?: string): Record<string, any>[];
        cachedDmSummaries(): { channel_id: string; id: string; authorId: string; hasQuestion: boolean; isBot: boolean; group: boolean; }[];
        cachedUnreadMessages(): Record<string, string[]>;
        /** Only fields known for this account are present. Unread is a flag, not a message count. */
        channelReadState(channelId: string): Equicord.ChannelReadState | undefined;
        /** Snapshot unread message channels, or recheck an earlier batch before sending it. */
        unreadChannels(batch?: readonly Equicord.ChannelAck[]): Equicord.ChannelAck[];
        activeChannelId(): string | null;
        /** Whether a Phoenix window is in the foreground. Always true off Windows for now. */
        windowFocused(): boolean;
        premiumType(): number | undefined;
        relationship(userId: string): Record<string, any> | undefined;
        friends(): Record<string, any>[];
        blocked(): Record<string, any>[];
        pendingRequests(): Record<string, any>[];
        voiceState(userId: string): Record<string, any> | undefined;
        voiceChannelUsers(channelId: string): Record<string, any>[];
        voiceStates(): Record<string, any>[];
        presence(userId: string): Record<string, any> | undefined;
        sessionPlatforms(): { client_info: { client: string }; status: string }[] | undefined;
        presenceByActivity(activityId: string): Record<string, any> | undefined;
        messages(channelId: string, limit?: number): Record<string, any>[];
        message(channelId: string, messageId: string): Record<string, any> | undefined;
        /** Frecency settings proto (type 2), kept current by USER_SETTINGS_PROTO_UPDATE. Undefined until loaded. */
        frecency(): Equicord.FrecencySettings | undefined;
        /** Fetches the frecency settings proto unless it is already loaded. */
        loadFrecency(): Promise<Equicord.FrecencySettings>;
        setFavoriteGif(item: { url: string; src: string; width: number; height: number; format: number; favorite: boolean; }): Promise<void>;
        reorderFavoriteEmojis(order: string[]): Promise<void>;
        /** The `/users/{id}/profile` response Phoenix last fetched and cached, for the guild when one is given. */
        profile(userId: string, guildId?: string): Record<string, any> | undefined;
        profilePronouns(): Record<string, string>;
    };
    /** Slash commands. They show in Phoenix's command picker, and a command name is taken by the first plugin to register it. */
    readonly commands: {
        /** Throws when the name is taken. Returns a function that removes it. */
        register(command: Equicord.SlashCommand): () => void;
        unregister(name: string): boolean;
        list(): Equicord.CommandInfo[];
        /** Shows a message only this client sees, from the bot "Equicord" unless message.author says otherwise. */
        sendBotMessage(channelId: string, message: string | Record<string, any>): Record<string, any>;
        findOption<T = any>(args: Equicord.CommandArgument[], name: string): T | undefined;
        findOption<T>(args: Equicord.CommandArgument[], name: string, fallbackValue: T): T;
        /** A snowflake for the current time, never the same twice. */
        generateId(): string;
        /** Fills displayName and displayDescription from name and description, in options and choices too. */
        prepareOption<O extends Equicord.CommandOption | Equicord.Command>(opt: O): O;
        readonly ApplicationCommandType: { readonly CHAT_INPUT: 1; readonly USER: 2; readonly MESSAGE: 3; readonly PRIMARY_ENTRY_POINT: 4; };
        readonly ApplicationCommandInputType: {
            readonly BUILT_IN: 0;
            readonly BUILT_IN_TEXT: 1;
            readonly BUILT_IN_INTEGRATION: 2;
            readonly BOT: 3;
            readonly PLACEHOLDER: 4;
        };
        readonly ApplicationCommandOptionType: {
            readonly SUB_COMMAND: 1;
            readonly SUB_COMMAND_GROUP: 2;
            readonly STRING: 3;
            readonly INTEGER: 4;
            readonly BOOLEAN: 5;
            readonly USER: 6;
            readonly CHANNEL: 7;
            readonly ROLE: 8;
            readonly MENTIONABLE: 9;
            readonly NUMBER: 10;
            readonly ATTACHMENT: 11;
        };
        readonly DraftType: {
            readonly ChannelMessage: 0;
            readonly ThreadSettings: 1;
            readonly FirstThreadMessage: 2;
            readonly ApplicationLauncherCommand: 3;
            readonly Poll: 4;
            readonly SlashCommand: 5;
            readonly ForwardContextMessage: 6;
            readonly InteractionModal: 7;
            readonly ScheduledMessage: 8;
        };
        /** Files picked for ATTACHMENT options, kept per channel under DraftType.SlashCommand until the next command or
         * clearAll. The upload id is the option name. */
        readonly uploads: {
            getUpload(channelId: string, uploadId: string, draftType: number): Equicord.CloudUpload | undefined;
            getUploads(channelId: string, draftType: number): Equicord.CloudUpload[];
            getFirstUpload(channelId: string, draftType: number): Equicord.CloudUpload | null;
            getUploadCount(channelId: string, draftType: number): number;
            clearAll(channelId: string, draftType: number): void;
        };
        readonly OptionalMessageOption: Equicord.CommandOption;
        readonly RequiredMessageOption: Equicord.CommandOption;
    };
    /** Exact shortcuts in the main Phoenix window on Windows x64. */
    readonly keyboard: {
        available(): boolean;
        /** Registers an unconditional shortcut. Throws on conflicts or unsupported hosts.
         * A match queues the action and consumes the key before gateway interceptors.
         * Queued actions expire on navigation, account change, disposal or plugin stop.
         * Use gateway.before for conditional cancellation. Returns the disposer.
         * A Ctrl+Alt key that types another character (AltGr text such as @ on a German layout) never matches. */
        register(options: {
            id: string;
            /** GPUI name such as "p", "f1", "space" or "up". */
            key: string;
            ctrl?: boolean;
            alt?: boolean;
            shift?: boolean;
            meta?: boolean;
            /** Defaults to "exclude". Allowing text focus requires Ctrl, Alt, Meta or a function key. */
            textInput?: "exclude" | "only" | "allow";
            /** Also consume auto-repeated keydowns and invoke the action on each. Defaults to false. */
            repeat?: boolean;
        }, action: () => void): () => void;
    };
    /** Both return a function that removes the handler. Handlers are removed when the plugin stops. */
    readonly gateway: {
        on(event: string, handler: Equicord.Listener): () => void;
        before(event: string, handler: Equicord.Interceptor): () => void;
        /** Intercepts outgoing Discord Gateway frames (IDENTIFY, PRESENCE_UPDATE, VOICE_STATE_UPDATE, etc.). */
        beforeSend(
            opOrName: string | number,
            handler: (data: any, frame: Equicord.OutboundGatewayFrame) => any | false,
        ): () => void;
        /** Observes outgoing Discord Gateway frames after send. */
        onSend(
            opOrName: string | number,
            handler: (data: any, frame: Equicord.OutboundGatewayFrame) => void,
        ): () => void;
        /** Queues an outgoing Discord Gateway frame `{"op": op, "d": d}` to send on the live session. */
        send(op: number, d?: any): void;
        /** Feeds an event to Phoenix as if the gateway sent it: MESSAGE_CREATE, MESSAGE_UPDATE, MESSAGE_DELETE,
         * MESSAGE_DELETE_BULK, MESSAGE_REACTION_ADD, MESSAGE_REACTION_REMOVE, TYPING_START, PRESENCE_UPDATE,
         * CALL_UPDATE, CHANNEL_UPDATE or THREAD_UPDATE. A channel or thread update replaces what Phoenix has, so pass the whole
         * payload the gateway sent, not only the changed fields. */
        dispatch(event: string, data: Record<string, any>): void;
    };
    /** Rejects when the status is not 2xx. The error has the response fields on it. */
    readonly RestAPI: {
        readonly get: Equicord.Request;
        readonly post: Equicord.Request;
        readonly put: Equicord.Request;
        readonly patch: Equicord.Request;
        readonly del: Equicord.Request;
        /** Runs before any outgoing Discord REST request. Mutate request.body or return { cancel: true }. */
        onBeforeRequest(handler: (request: Equicord.OutgoingRestRequest) => void | Equicord.Cancel): () => void;
    };
    readonly native: Equicord.Natives;
    readonly media: {
        /** Fires once on the first foreground frame of each plain native audio player on Windows x64. */
        onAudioReady?(handler: (player: Equicord.AudioPlayback) => void): () => void;
        /** Fires once on the first active frame with a native viewer or inline chat video clock on Windows x64. */
        onVideoReady?(handler: (player: Equicord.VideoPlayback) => void): () => void;
        /** Fires once when an active voice message starts playing in the foreground on Windows x64. */
        onVoiceMessageReady?(handler: (player: Equicord.VoiceMessagePlayback & { readonly playerId: string }) => void): () => void;
    };
    readonly voice: {
        /** The account's own voice state, or null when not connected. Reads cached state, never the network. */
        connection(): Equicord.VoiceConnection | null;
        /** Windows x64. Returns the native report for the current account, or null when unavailable.
         * Entries come from the report without inferred default or selected devices. */
        audioDevices?(): Promise<Equicord.VoiceAudioDevices | null>;
        /** Windows x64. The native Voice & Video menus as Phoenix normalizes them for the current account:
         * rows including the native default entry, and the ID each menu checks. Null when unavailable. */
        audioDeviceState?(): Promise<Equicord.VoiceAudioDeviceState | null>;
        /** Windows x64. Submit an exact ID from the current native device report or its normalized menu,
         * including "default". True means the native selection was submitted. Selection and persistence are
         * confirmed separately. */
        selectAudioDevice?(kind: Equicord.VoiceAudioDeviceKind, id: string): Promise<boolean>;
        /** Windows x64. Camera entries from the current account's native report, or null when unavailable.
         * Use videoDeviceState for the selected ID. */
        videoDevices?(): Promise<readonly Equicord.VoiceAudioDevice[] | null>;
        /** Windows x64. Native camera menu without a synthetic default row, or null when unavailable.
         * Selected is the normalized camera ID or null when the menu checks no row. */
        videoDeviceState?(): Promise<{
            readonly devices: readonly Equicord.VoiceAudioDevice[];
            readonly selected: string | null;
        } | null>;
        /** Windows x64. Submit an exact camera ID from the current native report. True means the native
         * selection was submitted. */
        selectVideoDevice?(id: string): Promise<boolean>;
        /** Ask the live gateway session to join a voice channel or call. Returns true when the request was queued
         * or the account is already there, false when the channel cannot carry voice, its server is unknown or
         * there is no session. Throws a TypeError for a malformed ID. Success of the join itself is observed through
         * onChange. */
        join(channelId: string, options?: Equicord.VoiceJoinOptions): boolean;
        /** Disconnect the current connection. False when not connected or there is no session. */
        leave(): boolean;
        /** The signed-in account's own connection changing, null after a disconnect. Returns the disposer. */
        onChange(handler: (connection: Equicord.VoiceConnection | null) => void): () => void;
        /** Every active stream in cached voice states and observed stream events. */
        streams(): readonly Equicord.StreamState[];
        /** One active stream, or null. Throws a TypeError for a malformed key. */
        stream(streamKey: string): Equicord.StreamState | null;
        /** The stream a user is sharing, or null. */
        streamOf(userId: string): Equicord.StreamState | null;
        /** Null for anything that is not a well-formed guild or call stream key. */
        parseStreamKey(streamKey: string): Equicord.StreamKeyParts | null;
        /** Builds a key. Omit guildId or pass null for a DM or group call. Throws a TypeError for a malformed ID. */
        streamKey(parts: { guildId?: string | null; channelId: string; ownerId: string; }): string;
        /** Streams starting, changing or ending, diffed after each stream or voice state event. Returns the disposer. */
        onStreamChange(handler: (change: Equicord.StreamChange) => void): () => void;
        /** Windows x64 only. Calls ringing this account, as DM or group channel ids. Empty elsewhere. */
        incomingCalls(): readonly string[];
        /** Windows x64 only. Answers the call ringing this account in a DM or group channel, voice only, through
         * the incoming call card's own Join. False when that channel is not ringing this account or the native
         * action is missing. Throws a TypeError for a malformed ID. */
        acceptIncomingCall(channelId: string): boolean;
        /** Windows x64 only. The incoming call card's own Dismiss for a call ringing this account. It is what
         * clicking Dismiss does, not a local ignore: for that, drop the account from the call's `ringing` in a
         * `CALL_CREATE` and `CALL_UPDATE` gateway before handler. Same results as acceptIncomingCall. */
        dismissIncomingCall(channelId: string): boolean;
    };
    readonly composer: {
        /** Last observed state for this mounted editor, or null when unavailable. Selection offsets are UTF-16. */
        getState(channelId: string): Equicord.ComposerState | null;
        /** Changes to a mounted editor on Windows x64. Unmounting emits a null state. */
        onChange(handler: (change: { readonly channelId: string; readonly state: Equicord.ComposerState | null }) => void): () => void;
        /** Intercept a native submit before local echo on Windows x64. Decide synchronously.
         * Return false to cancel, { content } to replace the text or nothing to continue.
         * For plain text only, { handled } cancels sending and runs the callback after
         * native revalidation. Return true within 10 seconds only after confirmed success
         * to clear the unchanged draft. Failure or a changed draft preserves the editor.
         * Throws if the native interception point is unavailable. Returns the disposer. */
        onBeforeSubmit(handler: (draft: Equicord.ComposerSubmit) =>
            void | false | { content: string } | { handled: () => boolean | Promise<boolean> }): () => void;
        getDraft(channelId: string): string;
        /** Last drawn selection in UTF-16 units. Equal bounds mark the caret. Null when unavailable. */
        getSelection(channelId: string): { start: number; end: number } | null;
        /** Queue a half-open UTF-16 range on Windows x64. Omit end to move the caret. */
        setSelection(channelId: string, start: number, end?: number): boolean;
        /** Queue the native editor for an eligible message when no inline edit is open. Does not submit an edit. */
        beginEdit(channelId: string, messageId: string): boolean;
        /** Queue native cancellation of this exact inline edit, discarding its unsaved changes. */
        cancelEdit(channelId: string, messageId: string): boolean;
        /** Queue a reply in a mounted main or sidebar chat on Windows x64. Defaults to mentioning eligible authors. */
        beginReply(channelId: string, messageId: string, mention?: boolean): boolean;
        /** Queue cancellation only for the specified pending reply. */
        clearReply(channelId: string, messageId: string): boolean;
        /** Queue a navigation to a visible cached message in the captured mounted chat pane. */
        jumpToMessage(channelId: string, messageId: string, sidebarMount?: string): boolean;
        /** Verify a message through authenticated REST and dispatch to the captured pane. Supply the opaque sidebarMount for sidebar requests. */
        jumpToMessageAsync(channelId: string, messageId: string, sidebarMount?: string): Promise<boolean>;
        /** Queue the native reply bar's jump to the specified pending reply. */
        jumpToReply(channelId: string, messageId: string): boolean;
        /** Queue a change to the specified reply's mention switch. */
        setReplyMention(channelId: string, messageId: string, mention: boolean): boolean;
        /** Queue focus in a mounted chat on Windows x64. */
        focus(channelId: string): boolean;
        /**
         * Stage up to 25 MiB in the active chat on Windows x64. Requires a plain filename. Does not send. The file is
         * remembered as this plugin's, see `ComposerAttachment.owned`, and is removed again when the plugin unloads
         * unless it was sent first. With `options.voice` an `.ogg` file is sent as a voice message, see
         * `ComposerVoiceMetadata`. Rejects with an invalid `voice` value.
         */
        addAttachment(channelId: string, filename: string, bytes: Uint8Array, options?: Equicord.ComposerAttachmentOptions): Promise<boolean>;
        /**
         * Stage Ogg Opus bytes as a voice message. Omitted `durationSeconds` or `waveform` come from
         * `audio.analyzeVoiceMessage`, which needs local FFmpeg. The filename defaults to `voice-message.ogg`.
         * Sending needs the message to hold only this file. Does not send.
         */
        addVoiceMessage(channelId: string, bytes: Uint8Array, options?: Partial<Equicord.ComposerVoiceMetadata> & { filename?: string }): Promise<boolean>;
        /** Staged files this plugin added and that have not been sent or removed. Null if the tray is unavailable. */
        getOwnedAttachments(channelId: string): readonly Equicord.ComposerAttachment[] | null;
        /** Remove this plugin's staged file `id`, then stage the new one. False, with nothing removed, for any other file. */
        replaceAttachment(channelId: string, id: string, filename: string, bytes: Uint8Array, options?: Equicord.ComposerAttachmentOptions): Promise<boolean>;
        /** Queue removal of every file this plugin staged in the channel. Returns how many removals were queued. */
        clearOwnedAttachments(channelId: string): number;
        /** Last drawn staged files on Windows x64. Null if the tray is unavailable. */
        getAttachments(channelId: string): readonly Equicord.ComposerAttachment[] | null;
        /** Queue removal of one file by its local staging key. */
        removeAttachment(channelId: string, id: string): boolean;
        /** Queue Phoenix's own Record Voice Message command in this chat on Windows x64. Requires the foreground main
         * window, this chat's focused input and a closed recorder. Phoenix asks for microphone access and shows its
         * recording bar. False when unavailable. Track progress with getState(channelId).voiceRecorderPhase. */
        startVoiceRecording(channelId: string): boolean;
        /** Queue the recorder's own stop for an active recording in this chat, opening Phoenix's preview. Never sends.
         * False when nothing is recording there or the native stop is unavailable. */
        stopVoiceRecording(channelId: string): boolean;
        /**
         * Queue removal of every staged file, or of those the filter accepts. Returns how many removals were queued,
         * 0 when the tray is unavailable. Throws a TypeError for a filter that is not a function.
         */
        clearAttachments(channelId: string, filter?: (file: Equicord.ComposerAttachment) => boolean): number;
        /** Last drawn reply on Windows x64. Null when absent or unavailable. */
        getReply(channelId: string): Equicord.ComposerReply | null;
        /** Drafts that are not empty, timestamp in ms of the last change. */
        getDrafts(): { channelId: string; draft: string; timestamp: number }[];
        /** Insert through Phoenix’s editor. Omit channelId for the main chat. */
        insertText(text: string, channelId?: string): void;
        getChannelId(): string | undefined;
        /** Replace the draft of a mounted chat. Omit channelId for the main chat. */
        setDraft(text: string, channelId?: string): void;
    };
    readonly messages: {
        /** Search one channel through the authenticated client API. Only hits in the requested channel
         * are returned. Does not navigate or add messages to the client store. */
        searchChannel(channelId: string, options?: Equicord.ChannelMessageSearchOptions): Promise<Equicord.ChannelMessageSearchResult>;
        /** Runs before a message is sent. Keep it fast, the send waits at most 100 ms. Returns a function that removes it. */
        onBeforeSend(
            handler: (
                channelId: string,
                message: Equicord.OutgoingMessage,
                options: Equicord.SendMessageOptions,
                props: Equicord.SendMessageProps,
            ) => void | Equicord.Cancel | Promise<void | Equicord.Cancel>,
        ): () => void;
        /** Runs before a message edit is saved. Keep it fast, the edit waits at most 100 ms. Returns a function that removes it. */
        onBeforeEdit(
            handler: (channelId: string, messageId: string, message: Equicord.EditedMessage) => void | Equicord.Cancel | Promise<void | Equicord.Cancel>,
        ): () => void;
        /** Reports entry and exit on a native reply preview on Windows x64. Does not fetch messages. */
        onReplyPreviewHover(handler: (event: Equicord.ReplyPreviewHoverEvent) => void): () => void;
        /** Reports entry and exit on a native Forwarded header on Windows x64.
         * Requires a visible cached source. Does not fetch or expose the original message. */
        onForwardPreviewHover(handler: (event: Equicord.ForwardPreviewHoverEvent) => void): () => void;
        /** Reports native message link entry and exit on Windows x64. Requires a visible cached
         * source without spoilers. Does not fetch or grant access to the destination. */
        onInlineLinkHover(handler: (event: Equicord.InlineLinkHoverEvent) => void): () => void;
        /** Reports a completed drag within one visible message or reply on Windows x64.
         * Requires a literal match in the cached body. Skips system, hidden and spoiler-bearing messages. */
        onSelection(handler: (event: Equicord.MessageSelectionEvent) => void): () => void;
        /** Observes newly revealed native text and code spoilers on Windows x64. */
        onSpoilerReveal(handler: (event: Equicord.SpoilerRevealEvent) => void): () => void;
        /** Runs on a left click on a message row. Returns a function that removes it. */
        onClick(
            handler: (message: Record<string, any>, channel: Record<string, any>, event: Equicord.MessageClickEvent) => void,
        ): () => void;
        /** Shows a client-only message with an optional bold title. An ephemeral self-authored
         * message without a supplied ID is a local draft preview and stays out of the shared cache. */
        sendBotMessage(channelId: string, message: string | Record<string, any>): Record<string, any>;
        /** Patches a cached message in shared stores and notifies local MESSAGE_UPDATE listeners. */
        updateMessage(channelId: string, messageId: string, patch?: Record<string, any>): boolean;
    };
    /** Users Phoenix has cached, and the signed in user. Undefined for anyone else. */
    readonly users: {
        get(id: string): Equicord.User | undefined;
    };
    readonly images: {
        decode(bytes: Uint8Array): Promise<Equicord.ImageFrame[]>;
        decodeVideo(bytes: Uint8Array, maxWidth: number, maxHeight: number): Promise<Equicord.ImageFrame[]>;
        thumbnail(bytes: Uint8Array, maxSide: number): Promise<Uint8Array>;
        /** Convert an encoded image or animation to a looping GIF without transferring raw frames to JS.
         * Fits proportionally at (0, 0), padding the right or bottom with transparency. Delays round to 10 ms.
         * Input and output each allow 8 MiB on QuickJS or 5 MiB on Stardust, 120 frames, sides from 1 to
         * 4096 pixels and 16,777,216 total pixels across all frames. Rejects oversized animations in full. */
        toGif(bytes: Uint8Array, width: number, height: number): Promise<Uint8Array>;
        text(width: number, text: string, options?: {
            /** TrueType bytes, or two faces in glyph lookup order. Up to 4 MiB combined.
             * Windows 10 build 15063 and later can unpack TrueType WOFF2 faces up to 12 MiB each. */
            font?: "sans-serif" | "serif" | "monospace" | Uint8Array | readonly [Uint8Array, Uint8Array];
            fontData?: Uint8Array;
            italic?: boolean;
            size?: number;
            padding?: number;
            color?: number;
            background?: number;
        }): Promise<Equicord.ImageFrame>;
        canvas(width: number, height: number, layers?: {
            image: Equicord.ImageFrame;
            x: number;
            y: number;
            width: number;
            height: number;
            /** Clockwise degrees after flipping. The rotated bounds are scaled to the layer width and height. */
            rotate?: number;
            flipX?: boolean;
            flipY?: boolean;
            smooth?: boolean;
        }[]): Promise<Equicord.ImageFrame>;
        exportIcon(path: string, color: number, format: "svg" | "png" | "jpeg" | "webp" | "gif" | "avif"): Promise<Uint8Array>;
        /** Paints a transparent layer using 0xRRGGBBAA colors. Erasers remove only earlier strokes.
         * Accepts up to 120 strokes and 8192 points total. Rejects excessive raster work. */
        paint(width: number, height: number, strokes: readonly Equicord.ImageStroke[]): Promise<Equicord.ImageFrame>;
        encodePng(image: Equicord.ImageFrame): Promise<Uint8Array>;
        encodeGif(frames: Equicord.ImageFrame[]): Promise<Uint8Array>;
    };
    /** Native OS JSON file picker/saver dialogs. */
    readonly files: {
        pickJson(): Promise<string | null>;
        /** accept is a comma list like ".mp3,.wav", anything else allows every file. Null when cancelled, rejects past 32 MiB in total. */
        pickFiles(options?: { accept?: string; multiple?: boolean }): Promise<{ name: string; bytes: Uint8Array }[] | null>;
        /** False when cancelled. */
        saveJson(defaultName: string, content: string): Promise<boolean>;
        /** Stage an encoded image in this channel’s composer without sending it. */
        attachImage?(channelId: string, bytes: Uint8Array, name?: string): Promise<boolean>;
        saveBytes(defaultName: string, bytes: Uint8Array, options?: boolean | { openText?: boolean; }): Promise<boolean>;
        /** level 0 stores, 1 to 9 deflate, defaults to 6. */
        zipSync(files: Record<string, Uint8Array>, options?: { level?: number }): Uint8Array;
    };
    /** Cached Discord user settings from Gateway READY / USER_SETTINGS_UPDATE + REST PATCH helper. */
    readonly userSettings: {
        get<T = any>(key: string, fallback?: T): T;
        getAll(): Record<string, any>;
        getProto(): string | null;
        /** Ordered native rail entries, including standalone servers. Null until settings arrive. */
        getGuildFolders(): Equicord.GuildFolder[] | null;
        update(patch: Record<string, any>): Promise<Equicord.Response>;
        definitions(): { group: string; name: string; }[];
        /** Plain Phoenix labels by asset domain and en-GB source text. Missing keys require a fallback. */
        nativeLabels(request: Record<string, readonly string[]>): Record<string, string>;
        getSetting<T = any>(group: string, name: string): T;
        updateSetting<T = any>(group: string, name: string, value: T | ((old: T) => T)): Promise<void>;
        updateGroup(group: string, fields: Record<string, unknown>): Promise<void>;
        onChange(handler: (data: Record<string, any>, event: string) => void): () => void;
        /**
         * Typed writes to the server rail's folders. Every call reads the current rail, validates its arguments and
         * rewrites it through `updateSetting`, so it is applied locally at once and rolled back if the PATCH fails.
         * A server must already be in the rail. Folder ids are signed decimal strings, server ids unsigned. Calls
         * reject with an Error for malformed or unknown ids, a name over 32 characters, a color outside 0 to 0xffffff
         * or before the settings arrive.
         */
        readonly folders: {
            /** Load the current account's folder settings if they were missing from the Gateway. */
            load(): Promise<void>;
            /** Group servers into a new folder at the first server's position. Resolves to the new folder id. */
            create(guildIds: readonly string[], options?: { name?: string; color?: number | null }): Promise<string>;
            /** An empty name removes the folder's name. */
            rename(folderId: string, name: string): Promise<void>;
            /** Null clears the color. */
            setColor(folderId: string, color: number | null): Promise<void>;
            /** Move a folder to a zero-based position among the rail entries. */
            reorder(folderId: string, index: number): Promise<void>;
            /** Move a server into a folder, or out of any folder with null. Index is within the folder. */
            moveGuild(guildId: string, folderId: string | null, index?: number): Promise<void>;
            /** Ungroup the folder. Its servers stay in the rail as standalone entries. */
            remove(folderId: string): Promise<void>;
        };
    };
    readonly audio: {
        readonly AudioType: typeof Equicord.AudioType;
        /** Analyze one complete Ogg Opus recording up to 32 MiB and ten minutes.
         * Requires local FFmpeg. Returns the duration and a base64 RMS waveform without playback or upload. */
        analyzeVoiceMessage?(bytes: Uint8Array): Promise<{ readonly durationSeconds: number; readonly waveform: string }>;
        /** Prepare a paused, in-memory Ogg Opus preview on Windows. Only call play() on a user action.
         * Shares the two-slot, 32 MiB analysis budget until delete(). Maximum duration is ten minutes.
         * No playback cache or audio processors. Dispose when closing the preview. */
        createVoicePreview?(bytes: Uint8Array, options?: Pick<Equicord.AudioPlayerOptions, "onEnded" | "onError">): Equicord.VoicePreview;
        /** audio is a Discord sound name such as "message1", an https or localhost URL, or a data URI. */
        createAudioPlayer(audio: string, options?: Equicord.AudioPlayerOptions): Equicord.AudioPlayer;
        playAudio(audio: string, options?: Equicord.AudioPlayerOptions): Equicord.AudioPlayer;
        identifyAudioType(audio: string): Equicord.AudioType;
        /** Runs for the audio of every plugin and for Discord's own sounds. */
        addAudioProcessor(key: string, processor: Equicord.AudioProcessor): void;
        removeAudioProcessor(key: string): void;
        defaultAudioNames(): string[];
        /** Discord's sound pack ids, "classic" first. */
        soundpacks(): string[];
        /** The sounds a pack replaces, by name, such as { message1: "bit_message1" } for "retro". */
        getSoundpackMap(pack: string): Record<string, string>;
        readonly audioProcessorFunctions: Record<string, Equicord.AudioProcessor>;
    };
    /** Strict localhost-only UDP & RFC 6455 WebSocket client for desktop companion apps (XSOverlay, Orbolay, Tidal). */
    readonly localSocket: {
        sendUdp(port: number, payload: string | Record<string, any>): number;
        connectWs(
            url: string,
            callbacks?: {
                onOpen?: () => void;
                onMessage?: (data: string) => void;
                onClose?: (code?: number) => void;
                onError?: (message?: string) => void;
            },
        ): {
            readonly id: number;
            send(payload: string | Record<string, any>): void;
            close(): boolean;
        };
    };
};

declare const console: Pick<typeof equicord.log, "info" | "warn" | "error"> & {
    log(...args: unknown[]): void;
    debug(...args: unknown[]): void;
};
declare function setTimeout(fn: (...args: any[]) => void, delay?: number, ...args: any[]): number;
declare function setInterval(fn: (...args: any[]) => void, delay?: number, ...args: any[]): number;
declare function clearTimeout(id?: number): void;
declare function clearInterval(id?: number): void;

/** Only https:// URLs, sent without Discord's token. Resolves for any status like the web fetch. */
declare function fetch(url: string | URL, init?: Equicord.FetchInit): Promise<Equicord.FetchResponse>;

declare class URL {
    constructor(url: string | URL, base?: string | URL);
    static canParse(url: string | URL, base?: string | URL): boolean;
    static parse(url: string | URL, base?: string | URL): URL | null;
    href: string;
    readonly origin: string;
    protocol: string;
    username: string;
    password: string;
    host: string;
    hostname: string;
    port: string;
    pathname: string;
    search: string;
    hash: string;
    readonly searchParams: URLSearchParams;
    toString(): string;
    toJSON(): string;
}

declare class URLSearchParams {
    constructor(init?: string | URLSearchParams | Record<string, string> | Iterable<readonly [string, string]>);
    readonly size: number;
    append(name: string, value: string): void;
    delete(name: string, value?: string): void;
    get(name: string): string | null;
    getAll(name: string): string[];
    has(name: string, value?: string): boolean;
    set(name: string, value: string): void;
    sort(): void;
    forEach(fn: (value: string, name: string, params: URLSearchParams) => void, self?: unknown): void;
    entries(): IterableIterator<[string, string]>;
    keys(): IterableIterator<string>;
    values(): IterableIterator<string>;
    [Symbol.iterator](): IterableIterator<[string, string]>;
    toString(): string;
}

declare class TextEncoder {
    readonly encoding: "utf-8";
    encode(text?: string): Uint8Array;
}

declare class TextDecoder {
    constructor(label?: string, options?: { fatal?: boolean; ignoreBOM?: boolean; });
    readonly encoding: "utf-8";
    decode(input?: ArrayBuffer | ArrayBufferView): string;
}

interface Uint8Array {
    toBase64(): string;
}

interface Uint8ArrayConstructor {
    fromBase64(data: string): Uint8Array;
}

declare function atob(data: string): string;
declare function btoa(data: string): string;
