cask "yaziver" do
  version "0.3.0"
  sha256 "22cfcb9c9107b8548d860fb6aee8cd3bd441a751cca930d486ea3e21e2bf8a02"

  url "https://github.com/crazymesut/yaziver/releases/download/v#{version}/YaziVer-macos.zip"
  name "YaziVer"
  desc "Silent printing from websites to local and network printers"
  homepage "https://github.com/crazymesut/yaziver"

  depends_on :macos

  app "YaziVer.app"

  uninstall launchctl: "net.mesutkurt.yaziver.agent",
            quit:      "net.mesutkurt.yaziver"

  zap trash: [
    "~/Library/Application Support/yaziver",
    "~/Library/LaunchAgents/net.mesutkurt.yaziver.agent.plist",
  ]

  caveats <<~EOS
    YaziVer is not notarized. If macOS says the app is damaged or cannot be opened, run:
      xattr -dr com.apple.quarantine /Applications/YaziVer.app
  EOS
end
