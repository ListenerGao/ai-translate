// 开机自启的 aitd（用户级 LaunchAgent，scripts/aitd-service.sh 安装）：看装没装、启停、重启。
import Darwin
import Foundation

public enum AitdService {
  public static let label = "com.listenergao.ai-translate.aitd"
  /** 停掉 aitd 时最多等多久：大于 model.ts 里停 llama-server 的 5 秒超时，避免强杀留下孤儿模型进程 */
  public static let stopTimeout: TimeInterval = 6

  /** launchctl 用的服务名：gui/<uid>/<label> */
  public static func target(uid: uid_t = getuid()) -> String {
    "gui/\(uid)/\(label)"
  }

  /**
   * 是否由 App 联动启停本机 LaunchAgent：普通打开 App 时联动（退出 App 一并停掉 aitd 和模型，再开时拉起）；
   * 调试指定 AIT_URL / AIT_HOME，或运行一次性调试参数（--snapshot / --probe / --download-model）时不碰主人的服务。
   */
  public static func shouldManageLaunchAgent(environment: [String: String], arguments: [String]) -> Bool {
    guard environment["AIT_URL"] == nil, environment["AIT_HOME"] == nil else { return false }
    return !arguments.contains(where: { $0 == "--snapshot" || $0 == "--probe" || $0 == "--download-model" })
  }

  /** 开机自启装了没有（launchctl print 能查到） */
  public static func isInstalled() -> Bool {
    run(["print", target()]) == 0
  }

  /** 从 launchctl print 输出里解析运行中的 PID；没在跑返回 nil */
  public static func parsePid(from output: String) -> pid_t? {
    var notRunning = false
    var pid: pid_t?
    for raw in output.split(whereSeparator: \.isNewline) {
      let line = raw.trimmingCharacters(in: .whitespaces)
      if line == "state = not running" { notRunning = true }
      if line.hasPrefix("pid = "), let value = pid_t(line.dropFirst("pid = ".count)), value > 0 {
        pid = value
      }
    }
    return notRunning ? nil : pid
  }

  /** 开机自启的 aitd 当前运行中的进程号；没装或没在跑返回 nil */
  public static func runningPid() -> pid_t? {
    guard let output = runOutput(["print", target()]) else { return nil }
    return parsePid(from: output)
  }

  /** 拉起已安装但当前停着的 aitd；没装返回 false */
  @discardableResult
  public static func start() -> Bool {
    guard isInstalled() else { return false }
    return run(["kickstart", target()]) == 0
  }

  /**
   * 停掉正在运行的 LaunchAgent aitd：发 SIGTERM（aitd 会先停掉模型再以退出码 0 退出，不触发 KeepAlive 重拉），
   * 等待进程退出。不发 SIGKILL，避免非 0 退出导致 launchd 立即重新拉起。没装或没在跑返回 false。
   */
  @discardableResult
  public static func stop(timeout: TimeInterval = stopTimeout) -> Bool {
    stop(
      timeout: timeout,
      runningPid: runningPid,
      sendSignal: { run(["kill", "SIGTERM", target()]) == 0 },
      isAlive: isProcessAlive,
      sleep: { usleep(useconds_t($0 * 1_000_000)) }
    )
  }

  @discardableResult
  static func stop(
    timeout: TimeInterval = stopTimeout,
    runningPid: () -> pid_t?,
    sendSignal: () -> Bool,
    isAlive: (pid_t) -> Bool,
    sleep: (TimeInterval) -> Void
  ) -> Bool {
    guard let pid = runningPid(), sendSignal() else { return false }
    let deadline = Date().addingTimeInterval(max(0, timeout))
    while isAlive(pid) && Date() < deadline {
      sleep(0.05)
    }
    return !isAlive(pid)
  }

  /** 重启 aitd：kickstart -k 先停再起；没装开机自启时返回 false */
  @discardableResult
  public static func restart() -> Bool {
    guard isInstalled() else { return false }
    return run(["kickstart", "-k", target()]) == 0
  }

  static func isProcessAlive(_ pid: pid_t) -> Bool {
    Darwin.kill(pid, 0) == 0 || errno == EPERM
  }

  /** 重启后没响应时去哪看原因：App 带起来的 aitd 写 aitd.log，开机自启的另有 launchd.log */
  public static var logHint: String {
    EmbeddedRuntime.current != nil
      ? "看 ~/Library/Application Support/ai-translate/logs/aitd.log"
      : "看 ~/Library/Application Support/ai-translate/logs/launchd.log"
  }

  public enum RestartResult: Sendable, Equatable {
    /** 已重启，模型正在加载 */
    case loading
    /** 没装开机自启 */
    case notInstalled
    /** 重启了，但 aitd 没在 10 秒内恢复，或没接受加载请求 */
    case notResponding
  }

  /**
   * 重启翻译服务并马上加载模型（主人 2026-10-20 要求，不等开机自启的 60 秒延时）：
   * kickstart 重启 aitd → 等它恢复响应（最多 10 秒）→ 请它马上加载模型。菜单栏和设置页共用。
   */
  public static func restartAndLoad(_ client: AitdClient) async -> RestartResult {
    let restarted = await Task.detached { restart() }.value
    guard restarted else { return .notInstalled }
    for _ in 0..<50 {
      if (try? await client.health()) != nil { break }
      try? await Task.sleep(for: .milliseconds(200))
    }
    do {
      try await client.loadModel()
      return .loading
    } catch {
      return .notResponding
    }
  }

  static func run(_ arguments: [String]) -> Int32 {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/bin/launchctl")
    process.arguments = arguments
    process.standardOutput = FileHandle.nullDevice
    process.standardError = FileHandle.nullDevice
    do {
      try process.run()
      process.waitUntilExit()
      return process.terminationStatus
    } catch {
      return -1
    }
  }

  static func runOutput(_ arguments: [String]) -> String? {
    let process = Process()
    let pipe = Pipe()
    process.executableURL = URL(fileURLWithPath: "/bin/launchctl")
    process.arguments = arguments
    process.standardOutput = pipe
    process.standardError = FileHandle.nullDevice
    do {
      try process.run()
      let data = pipe.fileHandleForReading.readDataToEndOfFile()
      process.waitUntilExit()
      guard process.terminationStatus == 0 else { return nil }
      return String(data: data, encoding: .utf8)
    } catch {
      return nil
    }
  }
}
