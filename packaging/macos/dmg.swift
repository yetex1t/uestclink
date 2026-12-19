import AppKit

// Foundation's standard bookmark also embeds the path of the writable DMG.
// Store only volume and file identifiers so the background travels with the image.
func bookmark(for file: URL) throws -> Data {
    let volume = file.deletingLastPathComponent()
    let info = try volume.resourceValues(forKeys: [.volumeUUIDStringKey, .volumeNameKey])
    let attrs = try FileManager.default.attributesOfItem(atPath: file.path)
    guard let uuid = info.volumeUUIDString, let name = info.volumeName,
          let inode = attrs[.systemFileNumber] as? NSNumber, let id = UInt32(exactly: inode) else {
        throw CocoaError(.fileReadCorruptFile)
    }

    // Bookmark values use little-endian words with four-byte alignment.
    func words(_ values: Int...) -> Data {
        values.map { UInt32($0).littleEndian }.withUnsafeBytes { Data($0) }
    }
    // Reserve the first word for the offset of the bookmark index.
    var body = Data(count: 4)
    var index = Data()
    @discardableResult func value(_ key: Int?, _ type: Int, _ bytes: Data) -> Int {
        let offset = body.count
        // Arrays reference their elements by offset. Only named values need index entries.
        if let key = key { index += words(key, offset, 0) }
        body += words(bytes.count, type) + bytes
        body += Data(count: (4 - body.count % 4) % 4)
        return offset
    }
    // The path and HFS+ file ID arrays each have one element at the volume root.
    let filename = value(nil, 0x101, Data(file.lastPathComponent.utf8))
    value(0x1004, 0x601, words(filename))
    let fileID = value(nil, 0x303, words(Int(id)))
    value(0x1005, 0x601, words(fileID))
    value(0x1010, 0x201, words(1, 0, 15, 0, 0, 0)) // regular file
    value(0x2010, 0x101, Data(name.utf8))
    value(0x2011, 0x101, Data(uuid.utf8))
    value(0x2020, 0x201, words(0x269, 1, 0x13ef, 1, 0, 0)) // read-only, ejectable disk image
    body.replaceSubrange(0..<4, with: words(body.count))
    body += words(index.count - 8, 0xfffffffe, 1, 0, index.count / 12) + index
    return Data("book".utf8) + words(48 + body.count, 0x10040000, 48) + Data(count: 32) + body
}

// Finder's .DS_Store uses big-endian words.
func words(_ values: Int...) -> Data {
    values.map { UInt32($0).bigEndian }.withUnsafeBytes { Data($0) }
}

func store(_ records: [Data]) -> Data {
    // A single 4 KiB leaf holds this layout. Bud1 block offsets start after
    // the four-byte version and encode log2(block size) in the low bits.
    var data = words(1) + Data("Bud1".utf8) + words(2048, 2048, 2048)
    func pad(to offset: Int) {
        data += Data(count: 4 + offset - data.count)
    }
    pad(to: 32)
    data += words(2, 0, records.count, 1, 4096) // B-tree header
    pad(to: 2048)
    // Block IDs 0 through 2 locate the allocator, B-tree header and leaf.
    data += words(3, 0, 2048 | 11, 32 | 5, 4096 | 12)
    pad(to: 2048 + 8 + 256 * 4)
    data += words(1) + Data([4]) + Data("DSDB".utf8) + words(1)
    // The header, allocator and leaf occupy the 32, 2048 and 4096 byte blocks.
    for power in 0..<32 {
        let free = (6...10).contains(power) || (13...30).contains(power)
        data += free ? words(1, 1 << power) : words(0)
    }
    pad(to: 4096)
    data += words(0, records.count)
    for record in records { data += record }
    pad(to: 8192)
    return data
}

func record(_ name: String, _ key: String, _ value: Data, type: String = "blob") -> Data {
    // Finder counts UTF-16 units for names and bytes for blobs.
    var data = words(name.utf16.count) + name.data(using: .utf16BigEndian)!
    data += Data((key + type).utf8)
    if type == "blob" { data += words(value.count) }
    return data + value
}

func plist(_ values: [String: Any]) throws -> Data {
    try PropertyListSerialization.data(fromPropertyList: values, format: .binary, options: 0)
}

// Finder saves absolute coordinates in points. Center on the build Mac's
// primary display and retain the original position for headless builds.
func windowBounds() -> String {
    // Allow 32 points for the title bar above the 640 by 320 background.
    var frame = NSRect(x: 200, y: 160, width: 640, height: 352)
    if let screen = NSScreen.screens.first?.visibleFrame {
        frame.origin.x = max(screen.minX, (screen.midX - frame.width / 2).rounded())
        frame.origin.y = max(screen.minY, (screen.midY - frame.height / 2).rounded())
    }
    return NSStringFromRect(frame)
}

func layout(_ volume: URL) throws {
    let background = volume.appendingPathComponent(".background.tiff")
    let window = try plist([
        "WindowBounds": windowBounds(),
        "ShowToolbar": false, "ShowSidebar": false, "ShowTabView": false,
        "ShowPathbar": false, "ShowStatusBar": false
    ])
    // Disable automatic arrangement so Finder honors the saved icon positions.
    let icons = try plist([
        "viewOptionsVersion": 1, "arrangeBy": "none", "labelOnBottom": true,
        "iconSize": 128.0, "textSize": 14.0, "gridSpacing": 100.0,
        "gridOffsetX": 0.0, "gridOffsetY": 0.0, "scrollPositionX": 0.0, "scrollPositionY": 0.0,
        "showIconPreview": false, "showItemInfo": false, "backgroundType": 2,
        "backgroundColorRed": 1.0, "backgroundColorGreen": 1.0, "backgroundColorBlue": 1.0
    ])
    // Keep records sorted by filename, then by key. The icon centers match dmg.svg.
    let data = try store([
        record(".", "bwsp", window),
        record(".", "icvl", Data("icnv".utf8), type: "type"),
        record(".", "icvp", icons),
        record(".", "pBBk", bookmark(for: background)),
        record(".", "vSrn", words(1), type: "long"),
        record("Applications", "Iloc", words(496, 146, 0xffffffff, 0xffff0000)),
        record("UESTCLink.app", "Iloc", words(144, 146, 0xffffffff, 0xffff0000))
    ])
    try data.write(to: volume.appendingPathComponent(".DS_Store"), options: .atomic)
}

do {
    try layout(URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true))
} catch {
    fputs("Cannot write DMG layout: \(error)\n", stderr)
    exit(1)
}
