import XCTest
import UIKit

final class BiroNativeGlassSmokeTests: XCTestCase {
    private func attach(_ name: String) {
        let image = XCUIScreen.main.screenshot()
        let attachment = XCTAttachment(screenshot: image)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    private func waitSelected(_ element: XCUIElement) -> Bool {
        let predicate = NSPredicate { _, _ in element.exists && element.isSelected }
        let expectation = XCTNSPredicateExpectation(predicate: predicate, object: nil)
        return XCTWaiter.wait(for: [expectation], timeout: 10) == .completed
    }

    func testOfficialNativeTabSelectionAndDrag() throws {
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier: "io.biro.cinema")
        let deny = "http://127.0.0.1:18889"
        app.launchEnvironment["HTTP_PROXY"] = deny
        app.launchEnvironment["HTTPS_PROXY"] = deny
        app.launchEnvironment["ALL_PROXY"] = deny
        app.launchEnvironment["NO_PROXY"] = "127.0.0.1,localhost"
        app.launchEnvironment["http_proxy"] = deny
        app.launchEnvironment["https_proxy"] = deny
        app.launchEnvironment["no_proxy"] = "127.0.0.1,localhost"
        app.launch()
        if UIDevice.current.userInterfaceIdiom == .pad {
            // This exact Chinese label belongs to the SwiftUI top pill; the web
            // route label contains a space ("AI 短剧") / alternate accessibility text.
            let ai = app.buttons.matching(NSPredicate(format: "label == %@", "AI短剧")).firstMatch
            XCTAssertTrue(ai.waitForExistence(timeout: 40), "iPad native AI pill missing")
            XCTAssertTrue(ai.isHittable)
            ai.tap()
            XCTAssertTrue(waitSelected(ai), "iPad native AI pill not selected after actual tap")
            attach("iPad-native-glass-AI-selected")
        } else {
            let keys = ["home", "all", "ai_short_drama", "calendar", "library", "profile"]
            let home = app.buttons["biro.native.tab.home"]
            XCTAssertTrue(home.waitForExistence(timeout: 40), "Native iPhone six-tab capsule missing")
            for key in keys {
                let tab=app.buttons["biro.native.tab.\(key)"]
                XCTAssertTrue(tab.exists && tab.isHittable, "Missing native first-level tab \(key)")
            }
            let ai = app.buttons["biro.native.tab.ai_short_drama"]
            ai.tap()
            XCTAssertTrue(waitSelected(ai), "Native AI tab failed actual tap")
            attach("iPhone-native-glass-AI-selected")
            ai.press(forDuration: 0.15, thenDragTo: home)
            XCTAssertTrue(waitSelected(home), "Native drag from AI to Home did not update selected tab")
            attach("iPhone-native-glass-after-drag")
        }
    }
}
