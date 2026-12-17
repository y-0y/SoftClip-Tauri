// Compiled only in a fresh temporary directory alongside v0.2 source copies.
// Never use the actual application entry point, clipboard, or user profile.
using System.Security.Cryptography;
using System.Text;
using SoftClip.Core;
using SoftClip.Desktop;

string action = args.Single();
string root = Path.GetFullPath("fixture");
string first = Path.GetFullPath("旧版");
string second = Path.GetFullPath("新版");
string prefsFile = Path.Combine(root, "preferences.json");
var stamp = DateTimeOffset.UtcNow;
var longText = new string('甲', 200) + "尾部目标";
var input = new ClipPayload(ClipKind.Text, Encoding.UTF8.GetBytes(longText));
var added = new ClipPayload(ClipKind.Text, Encoding.UTF8.GetBytes("Rust 回写 e\u0301\r\n🌏"));
var png = Convert.FromBase64String("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=");
var picture = new ClipPayload(ClipKind.Image,png,1,1,png,SHA256.HashData(new byte[]{1,0,0,0,1,0,0,0,255,255,255,255}));
void Require(bool ok) { if (!ok) throw new InvalidDataException("legacy fixture mismatch"); }
if (action == "seed")
{
    Require(!Directory.Exists(root));
    Directory.CreateDirectory(root);
    Directory.CreateDirectory(first);
    new Preferences(true,true,false,true,"Ctrl+Shift+B",["skip.exe"]).Write(prefsFile);
    var location = HistoryLocation.Load(root);
    using var source = location.Open();
    Require(source.Capture(input,stamp) == 1 && source.SetPinned(1,true,stamp));
    Require(source.Capture(picture,stamp) == 2);
    using var copy = location.Migrate(root,first,source,default).Store;
    Require(copy.Stats().Count == 2);
}
else if (action == "verify")
{
    var current = HistoryLocation.Load(root);
    Require(current.Folder == Path.Combine(second, "SoftClip History"));
    var prefs = Preferences.Read(prefsFile);
    Require(prefs.EverEnabled && !prefs.Recording && prefs.AutoPaste && prefs.Shortcut=="Ctrl+Alt+N" && prefs.Exclusions.Single()=="skip.exe");
    using var db = current.Open();
    Require(db.Stats().Count == 3 && db.Stats().PinnedCount == 1);
    Require(db.Capture(input,stamp) == 1 && db.Capture(picture,stamp) == 2 && db.Capture(added,stamp) == 3);
    Require(db.Query(null,true,"目标",0,1).Single().Id == 1);
    Require(db.Get(3)!.Data.SequenceEqual(added.Data) && db.ReadThumbnail(2)!.SequenceEqual(png));
    using var fresh = new HistoryStore(Path.GetFullPath("fresh"), new LocalProtection());
    Require(fresh.Stats().Count == 1 && fresh.Capture(added,stamp) == 1);
}
else throw new InvalidOperationException();
