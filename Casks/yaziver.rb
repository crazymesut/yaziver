cask "yaziver" do
  version "0.4.0"
  sha256 "b7107f8441e0c7b5efdcf9d2c61d0b48d9d394977cd700067b9df0a86937beca"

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
