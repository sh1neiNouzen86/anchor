import QtQuick
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui as Ui

Ui.Panel {
  id: root
  moduleName: "io.github.sh1neinouzen86.anchor"
  ipcTarget: moduleName
  implicitWidth: barButton.implicitWidth
  implicitHeight: barButton.implicitHeight
  property var accounts: []
  property var selected: null
  property string page: "accounts"
  property string forge: "github"
  property string notice: ""
  property bool noticeError: false
  property string listOutput: ""
  property string operationOutput: ""
  property string operation: ""
  property string pendingToken: ""
  property bool listOverflow: false
  readonly property bool busy: listProcess.running || actionProcess.running
  readonly property color foreground: Color.popups.text
  readonly property string fontFamily: bar ? bar.fontFamily : Style.font.family
  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  function refresh() {
    if (busy) return
    listOutput = ""; listOverflow = false
    listProcess.running = true
  }
  function start(kind, args, token) {
    if (busy) return
    operation = kind; operationOutput = ""; notice = ""; noticeError = false
    pendingToken = token || ""
    actionProcess.command = ["env", "ANCHOR_NO_BROWSER=1", "anchor"].concat(args)
    actionProcess.running = true
  }
  function key(a) { return a.host + "/" + a.username }
  function status(a) {
    if (!a.health) return strings.t("unchecked")
    if (!a.health.ok) return strings.t("failed")
    return a.health.warnings && a.health.warnings.length ? strings.t("warning") : strings.t("healthy")
  }
  function select(a) {
    selected = a; ownerInput.text = (a.owners || []).join(", "); page = "detail"; notice = ""
  }
  function addToken() {
    if (!tokenInput.text.trim()) { notice = strings.t("tokenRequired"); noticeError = true; return }
    var args = ["add", "--forge", forge, "--token-stdin"]
    if (hostInput.text.trim()) args.push("--host", hostInput.text.trim())
    var secret = tokenInput.text
    tokenInput.clear()
    start("add", args, secret)
    secret = ""
  }
  function replaceToken() {
    if (!selected) return
    if (!replaceInput.text.trim()) { notice = strings.t("tokenRequired"); noticeError = true; return }
    var secret = replaceInput.text
    replaceInput.clear()
    start("add", ["add", "--account", key(selected), "--token-stdin"], secret)
    secret = ""
  }
  function signIn() {
    var args = ["login", "--forge", forge]
    if (hostInput.text.trim()) args.push("--host", hostInput.text.trim())
    if (clientInput.text.trim()) args.push("--client-id", clientInput.text.trim())
    start("login", args)
  }
  function saveOwners() {
    if (!selected) return
    var raw = ownerInput.text.split(/[\s,]+/).filter(function(s) { return s.length > 0 })
    start("owners", ["owners", key(selected)].concat(raw))
  }
  onOpenedChanged: {
    if (opened) { if (!actionProcess.running) refresh(); Qt.callLater(function() { keys.forceActiveFocus() }) }
    else { tokenInput.clear(); replaceInput.clear(); pendingToken = "" }
  }
  Process {
    id: listProcess
    command: ["anchor", "ls", "--json"]
    stdout: SplitParser { onRead: function(line) {
      if (root.listOutput.length + line.length > 262144) { root.listOverflow = true; return }
      root.listOutput += line + "\n"
    } }
    onExited: function(code) {
      if (code !== 0 || root.listOverflow) { root.notice = strings.t("loadError"); root.noticeError = true; return }
      try {
        var parsed = JSON.parse(root.listOutput)
        if (!Array.isArray(parsed) || parsed.length > 500) throw new Error("invalid accounts")
        root.accounts = parsed.filter(function(a) { return a && typeof a.host === "string" && a.host.length <= 255 && typeof a.username === "string" && a.username.length <= 255 })
        if (root.selected) {
          var k = root.key(root.selected)
          root.selected = root.accounts.find(function(a) { return root.key(a) === k }) || null
        }
      } catch (e) { root.notice = strings.t("loadError"); root.noticeError = true }
      root.listOutput = ""
    }
  }
  Process {
    id: actionProcess
    stdinEnabled: true
    stdout: SplitParser { onRead: function(line) { root.appendOutput(line) } }
    stderr: SplitParser { onRead: function(line) { root.appendOutput(line) } }
    onStarted: {
      if (root.operation === "add") {
        actionProcess.write(root.pendingToken + "\n")
        root.pendingToken = ""
      }
    }
    onExited: function(code) {
      root.pendingToken = ""
      root.noticeError = code !== 0 && !(root.operation === "check" && code === 2)
      if (root.operationOutput.trim()) root.notice = root.operationOutput.trim()
      else root.notice = root.noticeError ? strings.t("actionFailed") : strings.t("done")
      if (!root.noticeError && ["add", "login", "remove"].indexOf(root.operation) >= 0) { root.page = "accounts"; root.selected = null }
      Qt.callLater(function() { root.refresh() })
    }
  }
  function appendOutput(line) {
    if (operationOutput.length < 12000) operationOutput += String(line).replace("Approve anchor in the browser that just opened.", "Approve Anchor at the address below.").slice(0, 2000) + "\n"
  }
  Ui.BarIconButton {
    id: barButton
    anchors.fill: parent
    bar: root.bar
    text: "⚓"
    tooltipText: strings.t("tooltip")
    onPressed: function(button) { root.toggle() }
  }
  Ui.KeyboardPanel {
    id: panel
    anchorItem: barButton; owner: root; bar: root.bar; open: root.opened
    focusTarget: keys; centerOnBar: false
    contentWidth: panel.fittedContentWidth(Style.space(480))
    contentHeight: panel.fittedContentHeight(body.implicitHeight, Style.space(700))
    Item {
      id: keys
      anchors.fill: parent
      focus: true
      Keys.onEscapePressed: {
        if (root.page === "accounts") root.close()
        else { root.page = "accounts"; tokenInput.clear(); replaceInput.clear(); root.notice = "" }
      }
      Column {
        id: body
        width: parent.width
        spacing: Style.spacing.sm
        Row {
          spacing: Style.spacing.sm
          Ui.Button { visible: root.page !== "accounts"; text: strings.t("back"); focusable: true; onClicked: { root.page = "accounts"; tokenInput.clear(); replaceInput.clear(); root.notice = "" } }
          Text { textFormat: Text.PlainText; text: strings.t("title"); color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true; anchors.verticalCenter: parent.verticalCenter }
        }
        Flickable {
          width: parent.width
          height: Math.min(content.implicitHeight, Style.space(460))
          contentHeight: content.implicitHeight
          clip: true
          Column {
            id: content
            width: parent.width
            spacing: Style.spacing.sm
            TextEdit {
              visible: root.notice !== "" || actionProcess.running
              width: parent.width
              readOnly: true; selectByMouse: true; wrapMode: TextEdit.Wrap
              textFormat: TextEdit.PlainText
              text: actionProcess.running ? (root.operationOutput || strings.t("working")) : root.notice
              color: root.noticeError ? Color.urgent : Color.muted
              font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall
            }
            Text { visible: root.page === "accounts" && root.accounts.length === 0 && !root.busy; width: parent.width; textFormat: Text.PlainText; wrapMode: Text.Wrap; text: strings.t("empty"); color: Color.muted; font.family: root.fontFamily; font.pixelSize: Style.font.body }
            Grid {
              id: accountGrid
              visible: root.page === "accounts" && root.accounts.length > 0
              width: parent.width
              spacing: Style.spacing.sm
              columns: Math.max(1, Math.floor((width + spacing) / (Style.space(195) + spacing)))
              Repeater {
                model: root.page === "accounts" ? root.accounts : []
                delegate: Rectangle {
                  required property var modelData
                  width: Math.max(0, (accountGrid.width - accountGrid.spacing * (accountGrid.columns - 1)) / accountGrid.columns)
                  height: Style.space(72)
                  radius: Style.cornerRadius
                  color: Style.selectedFillFor(root.foreground, Color.accent)
                  border.width: activeFocus ? 1 : 0
                  border.color: Color.accent
                  activeFocusOnTab: true
                  Keys.onReturnPressed: root.select(modelData)
                  Keys.onEnterPressed: root.select(modelData)
                  Keys.onSpacePressed: root.select(modelData)
                  Column {
                    anchors.left: parent.left; anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter
                    anchors.leftMargin: Style.space(10); anchors.rightMargin: Style.space(10)
                    spacing: Style.spacing.xs
                    Text { width: parent.width; textFormat: Text.PlainText; text: modelData.username; elide: Text.ElideRight; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body; font.bold: true }
                    Text { width: parent.width; textFormat: Text.PlainText; text: modelData.host; elide: Text.ElideRight; color: Color.muted; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
                    Text { width: parent.width; textFormat: Text.PlainText; text: root.status(modelData) + (modelData.default ? " · " + strings.t("default") : ""); elide: Text.ElideRight; color: Color.muted; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
                  }
                  MouseArea { anchors.fill: parent; onClicked: root.select(modelData); cursorShape: Qt.PointingHandCursor }
                }
              }
            }
            Column {
              visible: root.page === "add"; width: parent.width; spacing: Style.spacing.sm
              Ui.Dropdown { width: parent.width; label: strings.t("forge"); value: root.forge; options: [{value:"github",label:"GitHub"},{value:"gitlab",label:"GitLab"},{value:"forgejo",label:"Codeberg / Forgejo"},{value:"gitea",label:"Gitea"}]; onChanged: function(value) { root.forge = value } }
              Ui.TextField { id: hostInput; width: parent.width; placeholderText: strings.t("host"); enabled: !root.busy }
              Ui.TextField { id: clientInput; width: parent.width; placeholderText: strings.t("clientId"); enabled: !root.busy }
              Text { width: parent.width; textFormat: Text.PlainText; wrapMode: Text.Wrap; text: strings.t("authNote"); color: Color.muted; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              Ui.Button { text: strings.t("signIn"); bordered: true; focusable: true; enabled: !root.busy; onClicked: root.signIn() }
              Ui.TextField { id: tokenInput; width: parent.width; placeholderText: strings.t("token"); password: true; enabled: !root.busy }
              Ui.Button { text: strings.t("addToken"); bordered: true; focusable: true; enabled: !root.busy; onClicked: root.addToken() }
            }
            Column {
              visible: root.page === "detail" && !!root.selected; width: parent.width; spacing: Style.spacing.sm
              Text { width: parent.width; textFormat: Text.PlainText; wrapMode: Text.Wrap; text: root.selected ? root.key(root.selected) : ""; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body; font.bold: true }
              Text { width: parent.width; textFormat: Text.PlainText; wrapMode: Text.Wrap; text: root.selected ? root.status(root.selected) + (root.selected.health && root.selected.health.error ? "\n" + root.selected.health.error : "") + (root.selected.health && root.selected.health.warnings ? "\n" + root.selected.health.warnings.join("\n") : "") : ""; color: Color.muted; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              Ui.Button { text: strings.t("replaceToken"); bordered: true; focusable: true; enabled: !root.busy; onClicked: { root.notice = ""; root.page = "replace" } }
              Ui.Button { text: strings.t("makeDefault"); bordered: true; focusable: true; enabled: !root.busy && !!root.selected; onClicked: root.start("default", ["default", root.key(root.selected)]) }
              Ui.TextField { id: ownerInput; width: parent.width; placeholderText: strings.t("owners"); enabled: !root.busy }
              Ui.Button { text: strings.t("saveOwners"); bordered: true; focusable: true; enabled: !root.busy && !!root.selected; onClicked: root.saveOwners() }
              Ui.Button { text: strings.t("remove"); bordered: true; focusable: true; enabled: !root.busy; onClicked: root.page = "remove" }
            }
            Column {
              visible: root.page === "replace" && !!root.selected; width: parent.width; spacing: Style.spacing.sm
              Text { width: parent.width; textFormat: Text.PlainText; wrapMode: Text.Wrap; text: root.selected ? strings.t("replaceFor").arg(root.key(root.selected)) : ""; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body; font.bold: true }
              TextEdit { width: parent.width; readOnly: true; selectByMouse: true; wrapMode: TextEdit.Wrap; textFormat: TextEdit.PlainText; text: root.selected && root.selected.forge === "github" ? strings.t("patInstructions") : strings.t("otherInstructions"); color: Color.muted; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              Ui.TextField { id: replaceInput; width: parent.width; placeholderText: strings.t("token"); password: true; enabled: !root.busy }
              Ui.Button { text: strings.t("saveToken"); bordered: true; focusable: true; enabled: !root.busy; onClicked: root.replaceToken() }
            }
            Column {
              visible: root.page === "remove" && !!root.selected; width: parent.width; spacing: Style.spacing.sm
              Text { width: parent.width; textFormat: Text.PlainText; wrapMode: Text.Wrap; text: root.selected ? strings.t("confirmRemove").arg(root.key(root.selected)) : ""; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body }
              Ui.Button { text: strings.t("confirm"); bordered: true; focusable: true; enabled: !root.busy && !!root.selected; onClicked: root.start("remove", ["rm", root.key(root.selected)]) }
              Ui.Button { text: strings.t("cancel"); focusable: true; onClicked: root.page = "detail" }
            }
          }
        }
        Flow {
          width: parent.width; spacing: Style.spacing.sm
          visible: root.page === "accounts"
          Ui.Button { text: strings.t("add"); bordered: true; focusable: true; enabled: !root.busy; onClicked: { root.notice = ""; root.page = "add" } }
          Ui.Button { text: strings.t("import"); bordered: true; focusable: true; enabled: !root.busy; onClicked: root.start("import", ["import"]) }
          Ui.Button { text: strings.t("check"); bordered: true; focusable: true; enabled: !root.busy; onClicked: root.start("check", ["check"]) }
          Ui.Button { text: strings.t("sync"); bordered: true; focusable: true; enabled: !root.busy; onClicked: root.start("sync", ["sync"]) }
          Ui.Button { text: strings.t("doctor"); bordered: true; focusable: true; enabled: !root.busy; onClicked: root.start("doctor", ["doctor"]) }
        }
        Ui.Button { visible: actionProcess.running && root.operation === "login"; text: strings.t("cancelSignIn"); bordered: true; focusable: true; onClicked: actionProcess.signal(15) }
      }
    }
  }
}
