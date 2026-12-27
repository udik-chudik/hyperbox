import QtQuick
import QtCore
import QtTest
import Hyperbox
import "../../../ui/tests/support"

Item {
    id: test
    readonly property bool busy: driver.busy
    Main { id: main; width: 1280; height: 960 }
    TestEvent { id: events }
    Settings { id: reader; location: AppInfo.settingsFile; category: "advanced" }
    function find(item, name) {
        if (!item.visible) return null
        if (item.objectName === name) return item
        for (const child of item.children) {
            const found = find(child, name)
            if (found) return found
        }
        return null
    }
    function toggle() { return find(main.contentItem, "mailProxySwitch") }
    function field() { return find(main.contentItem, "mailProxyAddress") }
    function clickSwitch() {
        const item = toggle()
        events.mouseClick(item, item.width / 2, item.height / 2, Qt.LeftButton, Qt.NoModifier, -1)
    }
    function enter(text) {
        const input = field().input
        input.forceActiveFocus()
        input.remove(0, input.length)
        input.insert(0, text)
        input.textEdited()
        input.editingFinished()
    }
    StepDriver {
        id: driver
        windows: [main]
        steps: [
            { what: "open Advanced", until: () => main.visible && main.mailOpen,
              then: () => main.openSettingsSection("Advanced") },
            { what: "off by default", until: () => test.toggle()?.checked === false && !test.field(),
              then: () => test.toggle().forceActiveFocus() },
            { what: "enable", until: () => test.toggle()?.activeFocus, then: () => test.clickSwitch() },
            { what: "local endpoint", until: () => test.field()?.text === "127.0.0.1:10808",
              then: () => test.enter("127.0.0.1:65536") },
            { what: "bad port", until: () => !!test.field()?.error,
              then: () => test.enter("[::1]:1080") },
            { what: "save a valid address", until: () => {
                  reader.sync()
                  return test.field()?.error === "" && String(reader.value("mailProxyEnabled", false)) === "true"
                      && reader.value("mailProxyAddress", "") === "[::1]:1080"
              }, then: () => test.clickSwitch() },
            { what: "disable and remember address", until: () => {
                  reader.sync()
                  return !test.field() && String(reader.value("mailProxyEnabled", true)) === "false"
                      && reader.value("mailProxyAddress", "") === "[::1]:1080"
              } }
        ]
    }
}
