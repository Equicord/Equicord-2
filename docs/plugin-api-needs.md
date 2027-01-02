# What the patch-free plugins still need

Covers the 120 upstream plugins that have no webpack patches. Their ports match upstream as far as the API allows. This lists what is left and which plugins each missing piece blocks.

## Ready to port

The API exists, the port does not use it yet.

| API | Plugins | What they use |
| --- | --- | --- |
| UserSettings | profileSets | `status.customStatus` |
| | inRole | `appearance.developerMode` |
| ProfileCollections | reviewDB | profile card |

## Missing pieces

### Context menus

- Native folder menus pass the signed `folderId` to a `folder-context` callback. customFolderIcons and folderNotificationSettings use it. Verify the header menu live.
- Windows Stable displayed `#aa6746` and `#239fa1` independently on channel menu actions with and without icons, including hover. Verify thread and user menus separately.
- Verify activity and role settings targets, expressions without a dynamic Copy ID row and images without a Copy Attachment ID row: showRolesInChat, betterRoleContext, expressionManager, copyEmojiMarkdown
- Menu targets never come from translated labels. Native item IDs (including the GIF picker's `gif-picker-copy-link` and `favorite-gif*`), the callback vtables of rows only one menu kind builds (`context_menu_rows.rs`, including the quest actions menu) and the hooked text area builder decide the target. On Windows x64 Stable 2.0.102170 no native menu was found for `user-settings-cog` (betterSettings) or `vc-collapsible-ui-toolbar-menu` (collapsibleUi), and `registered-game-overflow-menu` (ignoreActivities) is a Leyline menu (`registered-game-overflow-menu`, rows `report` and `remove`) that needs its own hook like the folder menu. These get no plugin rows. Copy ID subjects are typed by the same vtables, so an English label alone no longer types an ID.

### Input

- The keyboard hook routes keydown, keyup and modifier changes to gateway observers on macOS, Windows arm64 and Linux arm64. Keydown cancellation is enabled only when the locator proves the native `PlatformInput` destructor and otherwise stays observer-only. Windows x64 cancellation was verified in Phoenix. The other hosts still need native cancellation and modifier checks. Shortcut registration and composer focus targeting have separate platform requirements.
- On Linux x64, a gateway before handler can cancel keydown once the native input destructor is located. Key observers still run if the destructor is unavailable. Verify Linux key cancellation against a native build.

- On Windows x64, a Ctrl+Alt key that types another character (AltGr text) never matches a registered shortcut.
- On Windows x64, `KeyEvent.composer` identifies the focused editor by channel and pane at dispatch. Check that it exists before handling a pane-specific shortcut. A settings input, a search field or uncertain ownership leaves this property absent. A synchronous before handler can return `false` to consume the key.

### Composer

- On Windows x64, `equicord.ui.userMentions.addInputAvatar(rule)` registers an editor rule separately from message rendering. Keep and call the returned disposer. Stable rendered the avatar in both editors. Removing and reapplying the rule restored identical editor images and preserved the caret.

- Queued editor operations expire when the calling plugin stops, reloads or changes account. A successful scheduling result does not guarantee a later mutation. Observe the target channel through `equicord.composer.getState(channelId)` before updating plugin UI.

- The composer API exposes the Windows x64 attachment tray. The live check covered an empty tray. Verify file staging and removal in each editor.
- `equicord.composer.clearAttachments(channelId, filter?)` removes every staged file, or those a filter accepts, through the same per-file native as `removeAttachment`. `@api/Composer` `createStagedOutput` uses it so petpet and gifMaker replace their earlier staged output. Verify both in a live tray with a user file present: only the plugin's own file may go.
- Staged-file ownership: every file staged through `addAttachment`, `addVoiceMessage` or `attachImage` is recorded host-side by plugin, channel and filename (`composer/staging/ledger.rs`, no bytes or paths). `getAttachments` marks rows `owned` for the calling plugin, `getOwnedAttachments`, `replaceAttachment` and `clearOwnedAttachments` act only on those, and the host removes a plugin's unsent files from the tray when it unloads. Rows leave the ledger when they leave the tray or are sent. Matching is by filename, so two plugins staging the same name in one channel replace each other's record. Verify live on a throwaway channel: unload a plugin that staged a file and check the user's own file stays.
- Voice-message metadata: `addAttachment(channel, "x.ogg", bytes, { voice: { durationSeconds, waveform } })` or `addVoiceMessage`. A single staged `.ogg` attachment gets `IS_VOICE_MESSAGE` (8192), `duration_secs` and `waveform` when Phoenix builds the message POST. Send listeners see the same upload. Phoenix's recorder still does not hand captured audio to plugins.
- The composer API can begin a native reply, change its mention and cancel it. Two consumers observed these transitions independently in each pane on Stable 2.0.102170. A live jump returned to the same test row after scrolling. Native edit state still needs live verification.
- On Windows x64, `equicord.composer.jumpToMessage(channelId, messageId, sidebarMount?)` queues the native jump for an eligible cached message in the mounted composer pane. It preserves any reply and revalidates channel and sidebar mount identity at dispatch. For an uncached target, `jumpToMessageAsync` validates a bounded authenticated history read before dispatching to the captured pane.
- `equicord.messages.searchChannel(channelId, options)` returns channel-scoped hits and a separate indexing result. When BetterSearch is enabled, the SidebarChat header's Search button opens the modal for the rendered sidebar channel.
- MessageBurst needs live proof that cancelling the native submission before local echo prevents failed rows. The current session does not permit sending.

### Server rail folders

- `equicord.userSettings.folders` (`create`, `rename`, `setColor`, `reorder`, `moveGuild`, `remove`) uses the native settings write path. FolderTools calls `load()` through Phoenix's authenticated REST transport when READY omits the group. The read preserves `guildPositions` and expires if the account or settings snapshot changes. Writes require the authoritative data version and confirm the updated group through a fresh read. A conflict refreshes the snapshot without replaying the write. Conditional creation and removal of a temporary one-server folder passed live and restored the original rail position. Reorder, rename and color changes still need live checks. [User Settings Proto](https://docs.discord.foundation/resources/user-settings-proto#get-user-settings-proto)

### Surfaces

- `SurfaceId` also has `messageList`, `composer`, `modal` and `profilePopout`, mapped to the native ids `chat-messages`, `composer-area`, `modal-host` and `profile-popout`. Each id was seen on screen before. Confirm a provider reaches each one on the current build.
- `memberList` (`member-list`, seen on screen) and `memberRow` (`member`, one element per row, seen on screen) cover the member list. `voicePanel` maps to `rtc-connection-panel`, found only in the binary string table (`voice_panel.rs`), so a provider may find no element until a live check confirms it. Locating it by panel strings is as far as offline work goes.
- On Windows x64, the GPUI draw hook queues stylesheet redraws for each observed window, including inactive ones. The redraw tests cover independent requests and closed-window cleanup. Verify style application and clearing in a native call, stream or soundboard popout.
- `classify_menu_ids` also knows guild (`mark-guild-read`, `guild-notifications`, `guild-settings`), channel (`mute-channel`, `unmute-channel`, `mark-channel-read`, `close-dm`) and user (`message-user`, `remove-friend`, `add-friend`, `accept-friend-request`, `make-dm-owner`) item ids read from the binary. None was seen in a live menu: open each menu in a second locale and check no `label fallback classified` line appears.

### Files and images

- Verify PNG and GIF staging through `attachImage` after switching editors. PetPet, SekaiStickers (Add to message) and GifMaker (Add to message) stage through `attachImage`. Quoter sends through REST and Remix saves, so neither stages. All need a verified live upload workflow. The tray exposes metadata and a removal action. Verify removal against the intended editor after remounting.
- Quoter and SekaiStickers can pass TrueType bytes to `images.text` and clockwise degrees to `images.canvas`. Windows also supports TrueType WOFF2 through DirectWrite. Verify actual font selection and bounds in both consumers.
- Remix can crop by positioning a layer at a negative offset on the output canvas. `images.paint` creates a transparent layer with brush paths and erasers. Keep the original image in a separate layer. Verify pointer input, drag capture and export. GifMaker has font selection and speech bubbles, and still needs video frame handling.

### Voice

- `openGoLive(channelId)` queues the native picker for the current voice channel. A true result means the request was queued. Phoenix still asks the user what to share. The request expires after five seconds and is checked against the original plugin, account, voice session, workspace and active window before delivery.
- On the reviewed Windows x64 host, `await equicord.voice.audioDevices?.()` returns the current account's reported input and output entries as `{ id, label }` arrays, or `null` when the native report is unavailable. Some reports come from the engine cache. Synthetic default entries and selected state are omitted. To select a device, pass `"input"` or `"output"` and an ID from the corresponding array to `await equicord.voice.selectAudioDevice?.(kind, id)`. A true result confirms submission to the native account task. The task rechecks exact report membership and the account before submitting.
- The scoped `setStreamQuality` action changed and restored the frame rate on the same live synthetic share. The resolution stayed fixed throughout that check. Resolution changes and plugin-facing capture completion still need live verification.

- On Windows with FFmpeg available, `equicord.audio.createVoicePreview?.(bytes)` prepares a paused Ogg Opus preview. Read its `duration` and `waveform` promises, call `play()` only on user request, and call `delete()` when replacing or dismissing it. `stop()` rewinds without releasing the player. Analysis and previews share two slots and a combined 32 MiB input limit. Each clip is limited to ten minutes. The preview stays out of the audio processor chain and playback cache.
- Pass the observed `playerId` with a delayed `controlVoiceMessage` action. A restarted stream on the same message gets a different ID. Read the new state before issuing another action. Viewer controls also expire when the native view moves between windows.

- Verify decoded waveforms, the native recorder and voice attachment workflow on Stable. The Windows x64 voice player API observes timestamps and playing state, and queues native play, pause, seek and speed cycling. Temporary rates are scoped to the active stream ID. Native speed changes expire pending overrides. Voice, video and plain audio readiness observers are optional. On Windows x64, `onAudioReady` identifies plain attachment players. Check the current `getAudioPlayback(playerId)` before queuing a rate with `controlAudioPlayback`. Player IDs are scoped to the corresponding native view lifetime. The player, lifetime, frame and command locators passed offline. Live media actions remain unverified.

- followVoiceUser and voiceRejoin join with gateway op 4, untested against Phoenix's voice connection

### Client state and actions

- On Windows x64 Stable 2.0.102170, `toggleQuickSwitcher` seeds the native field and runs the model's change handler.
- On Windows x64, use `getUserSettingsPages()` to enumerate native destination IDs and `openUserSettings(id)` to queue one. A true result acknowledges scheduling. Phoenix controls which pages are available. Settings and Quick Switcher requests expire after five seconds and are discarded on plugin unload or a change of account, workspace or window.
- Pause the client: f8break

### UI

- DM section `keyboardNavigation` applies to regular and unread shortcuts. The default `visible` follows the displayed rows. `expandedOnly` skips the entire collapsed section, even if it keeps the selected row visible. `always` includes collapsed members. Explicitly hidden channels stay excluded. Non-default policies require both native collectors.
- Notification callbacks belong to their card, toast or desktop action. The displayed card survives a full waiting queue. On desktop, a faded banner can still be activated from notification history. Activation is single-use and explicit dismissal retires the callback. Release plugin state on unload without relying on a desktop close callback.

- `equicord.ui.expressionPicker.add(id, meta, channelId)` limits a source to the named channel. Omit the last argument for a global source. Use the action's `channelId` for sidebar picks. Set `mediaKind` for a single category, or use `heading` once above a mixed gallery and translate the individual `categoryLabels`. Dispose registrations on stop.
- On Windows x64, `equicord.ui.profileDraft.addStage` offers one field change per click. Return text synchronously to propose an unsaved change, an empty string to clear the field, or `undefined` to cancel. The result expires after two seconds and requires the same focused editor and unchanged draft. Phoenix retains its own save and discard controls. On Stable, open Edit Profile from the account popout. Read-only and cancellation callbacks passed before and after reopening. profileSets stages the selected preset's name, pronouns and bio through it, a server profile uses the Server list. Applying text remains unverified.

- Open the full settings window from the toolbox and route commandPalette to Discord settings pages. `openEquicordSettings` opens core Equicord pages in a modal or launches QuickCSS. IconViewer and ThemeLibrary use separate modals. The `user_settings::OpenUserSettings` route opened Appearance on Windows x64 Stable and returned to both chats on close. Verify other page IDs and availability before wiring commands.
- Windows x64 native modal code blocks support selectable plain text and highlighted JSON. Both selected across lines and cleared selection on content replacement in a synthetic modal. Dragging inside the first word selected text. Updating the JSON block preserved the neighboring plain text selection. Verify the padding boundary, clipboard behavior and ViewRaw itself.
- `equicord.ui.codeBlocks.addTokens` matches the exact code body and, optionally, the exact fence language. An empty language matches a bare fence. Identical matching blocks in one message share the rule. On Windows Stable, local previews in both chat panes highlighted only the requested language when the JSON and Rust bodies matched. Hidden spoilers retain their native rendering.
- `UserGuildSettingsStore.isChannelMuted(guildId, channelId)` combines unexpired guild, channel and immediate parent mutes. Treat `undefined` as unknown until the store has the relevant data. Check thread membership mutes separately.
- Read `ComposerAttachment.spoiler` before previewing a staged file. A null value means the tray setting is unavailable. Changing the flag invalidates an earlier submit decision.
- `equicord.messages.onInlineLinkHover` reports message links in visible cached rows. The observer checks the source body before delivery. It does not fetch the destination. Verify hover and cleanup with a cached message link in each pane.
- Verify live overlay rendering for snowfall, cursorBuddy and partyMode on Windows arm64, Linux arm64 and Intel Mac. Check cursor alignment, idle redraw and click-through.
- Verify hideChatButtons on Linux and Windows arm64 in a running client. Both passed offline composer checks. Verify other native actions before suppressing the toggle.

## Not ported

Web or dev only: arRPC, devCompanion, elementHighlighter, screenRecorder (Equibop), userpluginInstaller, webpackTarball.

EquicordToolbox is native only, the TS copy was removed because `bridge::sources` skipped it.

folderNotificationSettings is new upstream and has no port yet.
