// macOS ImageIO encoder; each actual captured state is held for two seconds.
import Foundation
import ImageIO
let args = CommandLine.arguments
precondition(args.count == 3, "usage: swift encode.swift FRAMES OUTPUT.gif")
let destination = CGImageDestinationCreateWithURL(URL(fileURLWithPath: args[2]) as CFURL, "com.compuserve.gif" as CFString, 4, nil)!
CGImageDestinationSetProperties(destination, [kCGImagePropertyGIFDictionary: [kCGImagePropertyGIFLoopCount: 0]] as CFDictionary)
for i in 0..<4 {
 let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: args[1] + "/\(i).png") as CFURL, nil)!
 let frame = CGImageSourceCreateImageAtIndex(source, 0, nil)!
 CGImageDestinationAddImage(destination, frame, [kCGImagePropertyGIFDictionary: [kCGImagePropertyGIFDelayTime: 2.0]] as CFDictionary)
}
precondition(CGImageDestinationFinalize(destination), "GIF encoding failed")
