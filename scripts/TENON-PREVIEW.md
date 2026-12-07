# Tenon Preview on macOS

Preview is a separate, opt-in local build channel for comparing design iterations. Do not publish untested branches or update it from arbitrary GitHub pushes. The regular Tenon application, its server and its documents are not part of this channel.

After a design build passes its tests, publish the locally signed app:

    scripts/publish-preview-mac.sh \
      --app /absolute/path/to/the/tested/Tenon.app \
      --revision FULL_GIT_SHA \
      --expect-sha256 EXECUTABLE_SHA256 \
      --install-launcher

Get the binary hash with shasum -a 256 /path/to/Tenon.app/Contents/MacOS/tenon. The first publish installs Tenon Preview in the user's Applications folder. Publish also activates that verified revision for the next Preview launch. If Preview is running, it stays on the current revision until the user quits and opens Preview again; nothing closes automatically. The launcher uses a separate bundle identifier, settings and drafts.

Each published release remains stored separately, so a prior locally verified revision can be republished for a comparison. The script does not automatically download or run code, install a background service, or publish anything to GitHub.
