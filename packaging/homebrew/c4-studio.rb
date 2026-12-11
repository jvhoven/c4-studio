# Template for the C4 Studio cask in https://github.com/jvhoven/homebrew-tap.
# scripts/update-tap.sh fills in @VERSION@ and @SHA256@ on every release;
# edit this file, not the copy in the tap.
cask "c4-studio" do
  version "@VERSION@"
  sha256 "@SHA256@"

  url "https://github.com/jvhoven/homebrew-tap/releases/download/c4-studio-v#{version}/C4-Studio-#{version}-macos.dmg"
  name "C4 Studio"
  desc "Desktop editor for C4 software architecture models"
  homepage "https://github.com/jvhoven/homebrew-tap"

  depends_on arch: :arm64
  depends_on macos: ">= :monterey"

  app "C4 Studio.app"

  # The app isn't notarized by Apple, so macOS would refuse to open it.
  # Clearing the download quarantine lets it start normally.
  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{appdir}/C4 Studio.app"]
  end

  caveats <<~EOS
    The command line tool is a separate formula:
      brew install jvhoven/tap/c4

    C4 Studio reads its Lua config from ~/.config/c4studio/init.lua.
  EOS

  zap trash: [
    "~/.config/c4studio",
    "~/Library/Saved Application State/com.github.jvhoven.c4studio.savedState",
  ]
end
