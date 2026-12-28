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

    private func ownedControl(_ web: XCUIElement, identity: String, labels: [String], timeout: TimeInterval = 12) -> XCUIElement? {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            let byIdentity = web.buttons[identity]
            if byIdentity.exists && byIdentity.isHittable { return byIdentity }
            for label in labels {
                let byLabel = web.buttons.matching(NSPredicate(format: "label == %@", label))
                for candidate in byLabel.allElementsBoundByIndex where candidate.exists && candidate.isHittable {
                    return candidate
                }
            }
            RunLoop.current.run(until: Date().addingTimeInterval(0.35))
        }
        return nil
    }

    private func wakeHud(_ web: XCUIElement) {
        web.coordinate(withNormalizedOffset: CGVector(dx: 0.18, dy: 0.42)).tap()
    }

    func testNativeSearchKeyboardAndFixedPrediction() throws {
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier: "io.biro.cinema")
        let deny = "http://127.0.0.1:18889"
        for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy"] { app.launchEnvironment[key] = deny }
        app.launchEnvironment["NO_PROXY"] = "127.0.0.1,localhost"
        app.launchEnvironment["no_proxy"] = "127.0.0.1,localhost"
        app.launch()
        let isPad = UIDevice.current.userInterfaceIdiom == .pad
        let ai = isPad ? app.buttons.matching(NSPredicate(format: "label == %@", "AI短剧")).firstMatch : app.buttons["biro.native.tab.ai_short_drama"]
        XCTAssertTrue(ai.waitForExistence(timeout: 40) && ai.isHittable)
        ai.tap()
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 25))
        let card = web.staticTexts.matching(NSPredicate(format: "label == %@", "Biro CI 合成短剧")).firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: 35) && card.isHittable, "Owned local catalog was not loaded for search")
        if isPad {
            guard let search=ownedControl(web,identity:"openSearchBtn",labels:["搜索"],timeout:8) else { XCTFail("Web iPad search missing");return }
            search.tap()
        } else {
            let native=app.buttons["biro.native.search"]
            XCTAssertTrue(native.waitForExistence(timeout:8) && native.isHittable, "Native Glass search circle unavailable")
            native.tap()
        }
        let identified = web.descendants(matching:.any)["searchInput"].firstMatch
        let field = identified.exists ? identified : web.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout:12) && field.isHittable)
        field.tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout:10), "Actual software keyboard missing; hardware text alone is not enough")
        XCTAssertFalse(ai.isHittable, "Native navigation not hidden while Web search is open")
        RunLoop.current.run(until: Date().addingTimeInterval(1.5))
        attach("search-native-idle")
        field.typeText("Biro CI")
        let byID = web.descendants(matching:.any)["searchSuggestList"].firstMatch
        let byLabel = web.descendants(matching:.any).matching(NSPredicate(format:"label IN %@",["搜索联想","搜索预测","搜索建议"])).firstMatch
        let prediction = byID.waitForExistence(timeout:9) ? byID : byLabel
        XCTAssertTrue(prediction.waitForExistence(timeout:9), "Actual native WebView prediction list unavailable")
        RunLoop.current.run(until: Date().addingTimeInterval(1.4))
        attach("search-native-prediction")
        // Touch the real overflow region (not DOM scroll injection). Numeric
        // runner-only observer verifies a changed scrollTop with unchanged card.
        XCTAssertTrue(prediction.isHittable, "Prediction list not touchable")
        let from=prediction.coordinate(withNormalizedOffset: CGVector(dx:0.5,dy:0.80))
        let to=prediction.coordinate(withNormalizedOffset: CGVector(dx:0.5,dy:0.20))
        from.press(forDuration:0.05,thenDragTo:to)
        RunLoop.current.run(until: Date().addingTimeInterval(1.2))
        attach("search-native-scrolled")
        if isPad {
            XCUIDevice.shared.orientation = .landscapeRight
            RunLoop.current.run(until: Date().addingTimeInterval(1.6))
            attach("search-native-ipad-rotated")
            XCUIDevice.shared.orientation = .portrait
            RunLoop.current.run(until: Date().addingTimeInterval(1.5))
        }
        guard let clear=ownedControl(web,identity:"clearSearchInputBtn",labels:["清空输入"],timeout:8) else { XCTFail("Actual clear control unavailable");return }
        clear.tap()
        RunLoop.current.run(until: Date().addingTimeInterval(1.4))
        attach("search-native-restored")
        guard let close=ownedControl(web,identity:"closeSearchBtn",labels:["关闭搜索"],timeout:8) else { XCTFail("Actual search close unavailable");return }
        close.tap()
        XCTAssertTrue(ai.waitForExistence(timeout:10) && ai.isHittable, "Original native navigation did not restore")
        let hidden = NSPredicate { _, _ in !app.keyboards.firstMatch.exists }
        XCTAssertEqual(XCTWaiter.wait(for:[XCTNSPredicateExpectation(predicate:hidden,object:nil)],timeout:8),.completed,"Software keyboard remains after closing search")
        if !isPad { XCTAssertTrue(app.buttons["biro.native.search"].isHittable) }
        attach("search-native-closed")
    }

    func testOwnedNativeWebViewPlayback() throws {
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

        let isPad = UIDevice.current.userInterfaceIdiom == .pad
        let ai = isPad
            ? app.buttons.matching(NSPredicate(format: "label == %@", "AI短剧")).firstMatch
            : app.buttons["biro.native.tab.ai_short_drama"]
        XCTAssertTrue(ai.waitForExistence(timeout: 40) && ai.isHittable)
        ai.tap()

        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 25))
        let card = web.staticTexts.matching(NSPredicate(format: "label == %@", "Biro CI 合成短剧")).firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: 35) && card.isHittable, "Exact native synthetic catalog card not actually rendered")
        attach("owned-catalog-visible")
        card.tap()

        if let play = ownedControl(web, identity: "detailPlayPrimary", labels: ["播放", "立即播放", "开始播放", "继续播放"], timeout: 25) {
            play.tap()
        } else {
            XCTFail("Exact synthetic detail play control not hittable")
            return
        }
        // The runner's read-only fixture metrics independently verifies actual
        // source proxy, dimensions, decoded frames and a moving clock. XCUITest
        // only performs genuine native user interactions, never JS play/seek.
        wakeHud(web)
        guard let pause = ownedControl(web, identity: "mCenterPlayBtn", labels: ["播放暂停"], timeout: 30) else {
            XCTFail("Actual player controls not visible")
            return
        }
        RunLoop.current.run(until: Date().addingTimeInterval(2))
        attach("owned-playing")
        if !pause.isHittable { wakeHud(web) }
        guard let pauseNow = ownedControl(web, identity: "mCenterPlayBtn", labels: ["播放暂停"], timeout: 6) else {
            XCTFail("Pause button no longer accessible")
            return
        }
        pauseNow.tap()
        RunLoop.current.run(until: Date().addingTimeInterval(0.6))
        attach("owned-gray-before")
        let from = web.coordinate(withNormalizedOffset: CGVector(dx: 0.14, dy: 0.37))
        let to = web.coordinate(withNormalizedOffset: CGVector(dx: 0.14, dy: 0.56))
        from.press(forDuration: 0.05, thenDragTo: to)
        RunLoop.current.run(until: Date().addingTimeInterval(1.2))
        attach("owned-gray-after")

        let oldOrientation = XCUIDevice.shared.orientation
        if !isPad {
            wakeHud(web)
            if let rotate=ownedControl(web,identity:"mQuickFsBtn",labels:["切换横竖屏或全屏"],timeout:5) { rotate.tap() }
        }
        XCUIDevice.shared.orientation = .landscapeRight
        RunLoop.current.run(until: Date().addingTimeInterval(1))
        attach("owned-rotated")
        if !isPad {
            wakeHud(web)
            if let rotate=ownedControl(web,identity:"mQuickFsBtn",labels:["切换横竖屏或全屏"],timeout:5) { rotate.tap() }
        }
        XCUIDevice.shared.orientation = oldOrientation.isPortrait ? oldOrientation : .portrait
        RunLoop.current.run(until: Date().addingTimeInterval(1))
        attach("owned-rotation-return")

        wakeHud(web)
        guard let resume=ownedControl(web,identity:"mCenterPlayBtn",labels:["播放暂停"],timeout:8) else {
            XCTFail("Actual resume button unavailable after rotation")
            return
        }
        resume.tap()
        RunLoop.current.run(until: Date().addingTimeInterval(1.3))
        attach("owned-resumed")

        wakeHud(web)
        if let pip=ownedControl(web,identity:"mPlayerPipBtn",labels:["小窗播放"],timeout:5) {
            pip.tap()
            RunLoop.current.run(until: Date().addingTimeInterval(2))
            attach("owned-pip-request")
            // Actual OS background/foreground; simulator capability and actual
            // active PiP/handoff are verified independently, not inferred.
            XCUIDevice.shared.press(.home)
            RunLoop.current.run(until: Date().addingTimeInterval(1.3))
            attach("owned-pip-system-screen")
            app.activate()
            RunLoop.current.run(until: Date().addingTimeInterval(1.5))
            if let restore=ownedControl(web,identity:"pipReturnMainBtn",labels:["回到播放器","回到主播放器","返回播放器"],timeout:3) { restore.tap() }
            attach("owned-pip-return")
        }

        wakeHud(web)
        guard let close=ownedControl(web,identity:"closePlayerBtn",labels:["退出播放"],timeout:8) else {
            XCTFail("Actual close player button unavailable")
            return
        }
        close.tap()
        RunLoop.current.run(until: Date().addingTimeInterval(0.8))
        attach("owned-player-exited")
    }
}
