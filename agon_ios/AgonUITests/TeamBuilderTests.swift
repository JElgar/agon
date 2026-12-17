import XCTest

final class TeamBuilderTests: XCTestCase {
    @MainActor
    func testBalancedDrawAndShuffle() throws {
        let url = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "draws", withExtension: "json"))
        let draws = try JSONDecoder().decode([[[String]]].self, from: Data(contentsOf: url))
        let app = XCUIApplication()
        app.launch()
        XCTAssertTrue(app.staticTexts["Coming up"].waitForExistence(timeout: 10))
        app.tabBars.buttons["Profile"].tap()
        XCTAssertTrue(app.staticTexts["Your sports"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["@mayaellis"].exists)
        app.tabBars.buttons["Create"].tap()
        XCTAssertTrue(app.buttons["Match"].waitForExistence(timeout: 5))
        app.buttons["Match"].tap()
        XCTAssertTrue(app.staticTexts["Team builder"].waitForExistence(timeout: 10))
        let shuffle = app.buttons["shuffle"]
        for (index, teams) in draws.enumerated() {
            if index > 0 {
                XCTAssertTrue(shuffle.waitForExistence(timeout: 5))
                if !shuffle.isHittable { app.swipeUp() }
                shuffle.tap()
            }
            for (side, name) in ["Blues", "Reds"].enumerated() {
                for player in teams[side] {
                    XCTAssertTrue(app.staticTexts["\(name), \(player)"].waitForExistence(timeout: 3))
                }
            }
        }
    }
}
