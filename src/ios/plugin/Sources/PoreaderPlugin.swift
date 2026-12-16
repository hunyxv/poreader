import AVFoundation
import Foundation
import ImageIO
import MediaPlayer
import PhotosUI
import UIKit
import UniformTypeIdentifiers

/// Native audio engine for Poreader.
///
/// The Rust UI talks to this class through three `@objc` entry points (`dataDirectory`,
/// `pollState`, `command`). Everything that touches AVFoundation, UIKit or player state runs on
/// the main thread. The engine owns the queue, background playback, Now Playing info, remote
/// commands (lock screen / Bluetooth headsets), interruptions, route changes and the sleep timer,
/// so all of it keeps working while the WebView is suspended in the background.
@objc(PoreaderPlugin)
public final class PoreaderPlugin: NSObject {
    private struct QueueItem: Decodable {
        let bookId: String
        let bookTitle: String
        let title: String
        let path: String
        let coverPath: String?
        let chapterIndex: Int
        let chapterCount: Int
    }

    private enum PickerKind {
        case folder
        case coverFile(destination: String)
        case coverPhoto(destination: String)
    }

    private let player = AVPlayer()
    private let defaults = UserDefaults.standard
    private let dataDir: URL
    private let checkpointKey = "poreader.checkpoint.v1"
    private let speedKey = "poreader.speed.v1"

    private var queue: [QueueItem] = []
    private var currentIndex = 0
    private var events: [[String: Any]] = []
    private var speed: Float = 1.0
    private var finished = false
    private var currentDuration: Double = 0
    private var lastUserIntentPlaying = false
    private var wasPlayingBeforeInterruption = false
    private var interrupted = false
    private var didSetup = false

    private var sleepMode = "off"
    private var sleepDeadline: Date?
    private var sleepTimer: Timer?
    private var progressTimer: Timer?
    private var tickCount = 0

    private var itemStatusObservation: NSKeyValueObservation?
    private var timeControlObservation: NSKeyValueObservation?
    private var notificationTokens: [NSObjectProtocol] = []

    private var artworkKey = ""
    private var artwork: MPMediaItemArtwork?

    private var activePicker: PickerKind?
    private var folderPickerBusy = false

    public override init() {
        let fm = FileManager.default
        let support = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first ?? fm.temporaryDirectory
        var dir = support.appendingPathComponent("Poreader", isDirectory: true)
        try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? dir.setResourceValues(values)
        dataDir = dir
        super.init()
        if let saved = defaults.object(forKey: speedKey) as? Double {
            speed = Float(min(max(saved, 0.5), 3.0))
        }
        _ = onMain {
            self.ensureSetup()
            return true
        }
    }

    deinit {
        for token in notificationTokens {
            NotificationCenter.default.removeObserver(token)
        }
        progressTimer?.invalidate()
        sleepTimer?.invalidate()
    }

    // MARK: - FFI entry points

    @objc public func dataDirectory() -> String {
        return dataDir.path
    }

    @objc public func pollState() -> String {
        return onMain {
            self.snapshotJson()
        }
    }

    @objc public func command(_ json: String) -> String {
        return onMain {
            guard let data = json.data(using: .utf8),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let cmd = obj["cmd"] as? String
            else {
                return self.errorJson("命令格式错误")
            }
            return self.handle(cmd, obj)
        }
    }

    // MARK: - Setup

    private func onMain<T>(_ body: () -> T) -> T {
        if Thread.isMainThread {
            return body()
        }
        return DispatchQueue.main.sync(execute: body)
    }

    private func ensureSetup() {
        guard !didSetup else { return }
        didSetup = true
        configureAudioSession()
        configurePlayer()
        observeNotifications()
        configureRemoteCommands()
        UIApplication.shared.beginReceivingRemoteControlEvents()
    }

    private func configureAudioSession() {
        let session = AVAudioSession.sharedInstance()
        do {
            // Playback + spokenAudio is Apple's recommended combination for audiobooks.
            // A2DP keeps Bluetooth output in high quality; AirPlay is allowed as well.
            try session.setCategory(.playback, mode: .spokenAudio, options: [.allowBluetoothA2DP, .allowAirPlay])
        } catch {
            emit("error", message: "初始化音频会话失败：\(error.localizedDescription)")
        }
    }

    private func configurePlayer() {
        player.actionAtItemEnd = .pause
        player.automaticallyWaitsToMinimizeStalling = false
        timeControlObservation = player.observe(\.timeControlStatus, options: [.new]) { [weak self] _, _ in
            DispatchQueue.main.async {
                guard let self = self else { return }
                self.updateNowPlaying()
                self.persistCheckpoint()
                if self.player.timeControlStatus == .paused && !self.lastUserIntentPlaying {
                    self.stopProgressTimer()
                }
            }
        }
    }

    private func observeNotifications() {
        let nc = NotificationCenter.default
        let session = AVAudioSession.sharedInstance()
        notificationTokens.append(
            nc.addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: nil, queue: .main) { [weak self] note in
                guard let self = self,
                      let item = note.object as? AVPlayerItem,
                      item === self.player.currentItem
                else { return }
                self.trackDidEnd()
            }
        )
        notificationTokens.append(
            nc.addObserver(forName: AVAudioSession.interruptionNotification, object: session, queue: .main) { [weak self] note in
                self?.handleInterruption(note)
            }
        )
        notificationTokens.append(
            nc.addObserver(forName: AVAudioSession.routeChangeNotification, object: session, queue: .main) { [weak self] note in
                self?.handleRouteChange(note)
            }
        )
        notificationTokens.append(
            nc.addObserver(forName: AVAudioSession.mediaServicesWereResetNotification, object: session, queue: .main) { [weak self] _ in
                self?.handleMediaServicesReset()
            }
        )
    }

    private func configureRemoteCommands() {
        let center = MPRemoteCommandCenter.shared()

        center.playCommand.isEnabled = true
        center.playCommand.addTarget { [weak self] _ in
            guard let self = self else { return .commandFailed }
            return self.onMain {
                self.playCurrent()
                return .success
            }
        }

        center.pauseCommand.isEnabled = true
        center.pauseCommand.addTarget { [weak self] _ in
            guard let self = self else { return .commandFailed }
            return self.onMain {
                self.pauseCurrent()
                return .success
            }
        }

        center.togglePlayPauseCommand.isEnabled = true
        center.togglePlayPauseCommand.addTarget { [weak self] _ in
            guard let self = self else { return .commandFailed }
            return self.onMain {
                if self.isPlayerActive() {
                    self.pauseCurrent()
                } else {
                    self.playCurrent()
                }
                return .success
            }
        }

        center.nextTrackCommand.isEnabled = true
        center.nextTrackCommand.addTarget { [weak self] _ in
            guard let self = self else { return .commandFailed }
            return self.onMain {
                if self.queue.isEmpty {
                    return .noSuchContent
                }
                if self.currentIndex + 1 >= self.queue.count {
                    self.emit("error", message: "已经是最后一集")
                    return .noSuchContent
                }
                let autoplay = self.isPlayerActive()
                self.loadTrack(index: self.currentIndex + 1, position: 0, autoplay: autoplay, finished: false)
                return .success
            }
        }

        center.previousTrackCommand.isEnabled = true
        center.previousTrackCommand.addTarget { [weak self] _ in
            guard let self = self else { return .commandFailed }
            return self.onMain {
                self.previousInternal()
                return .success
            }
        }

        center.changePlaybackPositionCommand.isEnabled = true
        center.changePlaybackPositionCommand.addTarget { [weak self] event in
            guard let self = self,
                  let event = event as? MPChangePlaybackPositionCommandEvent
            else { return .commandFailed }
            return self.onMain {
                self.seekTo(event.positionTime)
                return .success
            }
        }

        for (command, interval) in [(center.skipForwardCommand, 15.0), (center.skipBackwardCommand, 15.0)] {
            command.isEnabled = true
            command.preferredIntervals = [NSNumber(value: interval)]
            command.addTarget { [weak self] event in
                guard let self = self else { return .commandFailed }
                let delta = (event as? MPSkipIntervalCommandEvent)?.interval ?? interval
                return self.onMain {
                    let signed = command === center.skipForwardCommand ? delta : -delta
                    self.seekTo(self.currentPosition() + signed)
                    return .success
                }
            }
        }

        center.seekForwardCommand.isEnabled = false
        center.seekBackwardCommand.isEnabled = false
        center.changeRepeatModeCommand.isEnabled = false
        center.changeShuffleModeCommand.isEnabled = false
        center.stopCommand.isEnabled = false
    }

    // MARK: - Command handling

    private func handle(_ cmd: String, _ obj: [String: Any]) -> String {
        ensureSetup()
        switch cmd {
        case "loadQueue":
            return handleLoadQueue(obj)
        case "updateQueue":
            return handleUpdateQueue(obj)
        case "play":
            playCurrent()
            return okJson()
        case "pause":
            pauseCurrent()
            return okJson()
        case "toggle":
            if isPlayerActive() {
                pauseCurrent()
            } else {
                playCurrent()
            }
            return okJson()
        case "seek":
            guard !queue.isEmpty else { return errorJson("还没有可以播放的内容") }
            seekTo(doubleValue(obj["position"]))
            return okJson()
        case "skip":
            guard !queue.isEmpty else { return errorJson("还没有可以播放的内容") }
            seekTo(currentPosition() + doubleValue(obj["delta"]))
            return okJson()
        case "next":
            guard !queue.isEmpty else { return errorJson("还没有可以播放的内容") }
            guard currentIndex + 1 < queue.count else { return errorJson("已经是最后一集") }
            loadTrack(index: currentIndex + 1, position: 0, autoplay: isPlayerActive(), finished: false)
            return okJson()
        case "prev":
            guard !queue.isEmpty else { return errorJson("还没有可以播放的内容") }
            previousInternal()
            return okJson()
        case "setSpeed":
            let newSpeed = Float(min(max(doubleValue(obj["speed"]), 0.5), 3.0))
            speed = newSpeed
            defaults.set(Double(newSpeed), forKey: speedKey)
            if isPlayerActive() {
                player.rate = newSpeed
            }
            updateNowPlaying()
            return okJson()
        case "setSleepTimer":
            setSleepTimer(minutes: intValue(obj["minutes"]))
            return okJson()
        case "setSleepChapterEnd":
            cancelSleepInternal()
            sleepMode = "chapterEnd"
            return okJson()
        case "cancelSleep":
            cancelSleepInternal()
            return okJson()
        case "pickFolder":
            return presentFolderPicker()
        case "pickCoverPhoto":
            let destination = stringValue(obj["destination"])
            return presentPhotoPicker(destination: destination)
        case "pickCoverFile":
            let destination = stringValue(obj["destination"])
            return presentCoverFilePicker(destination: destination)
        case "getCheckpoint":
            let cp = defaults.dictionary(forKey: checkpointKey)
            return jsonString(["ok": true, "checkpoint": cp ?? NSNull()])
        default:
            return errorJson("未知命令：\(cmd)")
        }
    }

    private func handleLoadQueue(_ obj: [String: Any]) -> String {
        guard let rawQueue = obj["queue"],
              let data = try? JSONSerialization.data(withJSONObject: rawQueue),
              let items = try? JSONDecoder().decode([QueueItem].self, from: data)
        else {
            return errorJson("播放队列格式无效")
        }
        guard !items.isEmpty else {
            return errorJson("播放队列为空")
        }
        let index = min(max(intValue(obj["index"]), 0), items.count - 1)
        let position = max(0, doubleValue(obj["position"]))
        let autoplay = boolValue(obj["autoplay"])
        let markFinished = boolValue(obj["finished"])
        queue = items
        currentIndex = index
        loadTrack(index: index, position: position, autoplay: autoplay, finished: markFinished)
        return okJson()
    }

    private func handleUpdateQueue(_ obj: [String: Any]) -> String {
        guard let rawQueue = obj["queue"],
              let data = try? JSONSerialization.data(withJSONObject: rawQueue),
              let items = try? JSONDecoder().decode([QueueItem].self, from: data),
              !items.isEmpty
        else {
            return errorJson("播放队列格式无效")
        }
        guard let current = queue[safe: currentIndex] else {
            return errorJson("当前没有加载播放队列")
        }
        guard let newIndex = items.firstIndex(where: {
            $0.bookId == current.bookId && $0.chapterIndex == current.chapterIndex && $0.path == current.path
        }) else {
            return errorJson("播放队列与当前内容不一致")
        }
        queue = items
        currentIndex = newIndex
        updateNowPlaying()
        persistCheckpoint()
        return okJson()
    }

    // MARK: - Queue and transport

    private func loadTrack(index: Int, position: Double, autoplay: Bool, finished markFinished: Bool = false) {
        guard queue.indices.contains(index) else { return }
        currentIndex = index
        finished = markFinished
        currentDuration = 0
        itemStatusObservation?.invalidate()

        let item = AVPlayerItem(url: URL(fileURLWithPath: queue[index].path))
        item.audioTimePitchAlgorithm = .spectral
        itemStatusObservation = item.observe(\.status, options: [.new]) { [weak self] observed, _ in
            DispatchQueue.main.async {
                guard let self = self, self.player.currentItem === observed else { return }
                if observed.status == .readyToPlay {
                    let duration = observed.duration.seconds
                    if duration.isFinite && duration > 0 {
                        self.currentDuration = duration
                    }
                    self.updateNowPlaying()
                } else if observed.status == .failed {
                    self.player.pause()
                    self.lastUserIntentPlaying = false
                    self.finished = false
                    self.stopProgressTimer()
                    let chapter = self.queue[safe: self.currentIndex]?.title ?? "音频文件"
                    self.emit("error", message: "无法播放“\(chapter)”，请检查音频文件是否存在或格式是否受支持")
                    self.updateNowPlaying()
                    self.persistCheckpoint()
                }
            }
        }

        player.replaceCurrentItem(with: item)
        player.actionAtItemEnd = .pause

        let target = max(0, position)
        if target > 0 {
            player.seek(
                to: CMTime(seconds: target, preferredTimescale: 600),
                toleranceBefore: .zero,
                toleranceAfter: .zero
            ) { [weak self] _ in
                DispatchQueue.main.async {
                    guard let self = self else { return }
                    self.updateNowPlaying()
                    self.persistCheckpoint()
                }
            }
        }

        if autoplay && !markFinished {
            playCurrent()
        } else {
            lastUserIntentPlaying = false
            player.pause()
            stopProgressTimer()
            updateNowPlaying()
            persistCheckpoint()
        }
    }

    private func playCurrent() {
        ensureSetup()
        guard !queue.isEmpty else { return }
        if finished {
            // "Play" on a finished book starts it again from the first chapter.
            currentIndex = 0
            loadTrack(index: 0, position: 0, autoplay: true, finished: false)
            return
        }
        if player.currentItem == nil {
            loadTrack(index: currentIndex, position: 0, autoplay: true, finished: false)
            return
        }
        let duration = effectiveDuration()
        let now = currentPosition()
        if duration > 0 && now >= duration - 0.05 {
            if currentIndex + 1 < queue.count {
                loadTrack(index: currentIndex + 1, position: 0, autoplay: true, finished: false)
            } else {
                currentIndex = 0
                loadTrack(index: 0, position: 0, autoplay: true, finished: false)
            }
            return
        }
        guard activateAudioSession() else {
            lastUserIntentPlaying = false
            player.pause()
            updateNowPlaying()
            return
        }
        finished = false
        interrupted = false
        lastUserIntentPlaying = true
        player.playImmediately(atRate: speed)
        startProgressTimer()
        updateNowPlaying()
        persistCheckpoint()
    }

    private func pauseCurrent() {
        player.pause()
        lastUserIntentPlaying = false
        interrupted = false
        stopProgressTimer()
        updateNowPlaying()
        persistCheckpoint()
    }

    private func previousInternal() {
        guard !queue.isEmpty else { return }
        let active = isPlayerActive()
        if currentPosition() > 5.0 && !finished {
            seekTo(0)
            if active {
                playCurrent()
            }
            return
        }
        if currentIndex > 0 {
            loadTrack(index: currentIndex - 1, position: 0, autoplay: active, finished: false)
            return
        }
        finished = false
        seekTo(0)
        if active {
            playCurrent()
        }
    }

    private func seekTo(_ seconds: Double) {
        guard !queue.isEmpty else { return }
        let duration = effectiveDuration()
        var target = max(0, seconds)
        if duration > 0 {
            target = min(target, duration)
        }
        if finished && (!duration.isFinite || target < duration - 0.25) {
            finished = false
        }
        player.seek(
            to: CMTime(seconds: target, preferredTimescale: 600),
            toleranceBefore: .zero,
            toleranceAfter: .zero
        ) { [weak self] done in
            DispatchQueue.main.async {
                guard let self = self, done else { return }
                self.updateNowPlaying()
                self.persistCheckpoint()
            }
        }
        updateNowPlaying()
        persistCheckpoint()
    }

    private func trackDidEnd() {
        guard !queue.isEmpty else { return }
        currentDuration = max(currentDuration, effectiveDuration())
        if finished { return }
        if sleepMode == "chapterEnd" {
            cancelSleepInternal()
            if currentIndex + 1 < queue.count {
                loadTrack(index: currentIndex + 1, position: 0, autoplay: false, finished: false)
            } else {
                markFinished()
            }
            emit("sleepTimerFired", message: "本集已播完，已停止播放")
            return
        }
        if currentIndex + 1 < queue.count {
            let shouldPlay = lastUserIntentPlaying || isPlayerActive()
            loadTrack(index: currentIndex + 1, position: 0, autoplay: shouldPlay, finished: false)
        } else {
            markFinished()
        }
    }

    private func markFinished() {
        player.pause()
        stopProgressTimer()
        finished = true
        lastUserIntentPlaying = false
        currentDuration = max(currentDuration, effectiveDuration())
        updateNowPlaying()
        persistCheckpoint()
        let title = queue[safe: currentIndex]?.bookTitle ?? "本书"
        emit("bookFinished", message: "已听完《\(title)》")
    }

    private func activateAudioSession() -> Bool {
        do {
            try AVAudioSession.sharedInstance().setActive(true)
            return true
        } catch {
            emit("error", message: "无法开始播放：\(error.localizedDescription)")
            return false
        }
    }

    private func isPlayerActive() -> Bool {
        return player.timeControlStatus == .playing || player.timeControlStatus == .waitingToPlayAtSpecifiedRate
    }

    private func currentPosition() -> Double {
        let seconds = player.currentTime().seconds
        return seconds.isFinite ? max(0, seconds) : 0
    }

    private func effectiveDuration() -> Double {
        if let duration = player.currentItem?.duration.seconds, duration.isFinite, duration > 0 {
            currentDuration = duration
        }
        return currentDuration
    }

    private func startProgressTimer() {
        guard progressTimer == nil else { return }
        let timer = Timer(timeInterval: 1.0, target: self, selector: #selector(progressTick), userInfo: nil, repeats: true)
        RunLoop.main.add(timer, forMode: .common)
        progressTimer = timer
    }

    private func stopProgressTimer() {
        progressTimer?.invalidate()
        progressTimer = nil
    }

    @objc private func progressTick() {
        guard !queue.isEmpty else {
            stopProgressTimer()
            return
        }
        updateNowPlaying()
        tickCount += 1
        if tickCount % 2 == 0 {
            persistCheckpoint()
        }
    }

    // MARK: - Audio session / interruptions / route changes

    private func handleInterruption(_ note: Notification) {
        guard let info = note.userInfo,
              let type = AVAudioSession.InterruptionType(rawValue: uintValue(info[AVAudioSessionInterruptionTypeKey]))
        else { return }

        if type == .began {
            wasPlayingBeforeInterruption = lastUserIntentPlaying
            interrupted = true
            if wasPlayingBeforeInterruption {
                player.pause()
            }
            updateNowPlaying()
            persistCheckpoint()
            if wasPlayingBeforeInterruption {
                emit("interruptionBegan", message: "音频被中断，已暂停播放")
            }
        } else if type == .ended {
            interrupted = false
            let options = AVAudioSession.InterruptionOptions(rawValue: uintValue(info[AVAudioSessionInterruptionOptionKey]))
            let shouldResume = options.contains(.shouldResume) && wasPlayingBeforeInterruption
            wasPlayingBeforeInterruption = false
            if shouldResume {
                playCurrent()
            } else {
                lastUserIntentPlaying = false
                stopProgressTimer()
                updateNowPlaying()
                persistCheckpoint()
            }
        }
    }

    private func handleRouteChange(_ note: Notification) {
        guard let info = note.userInfo,
              let reason = AVAudioSession.RouteChangeReason(rawValue: uintValue(info[AVAudioSessionRouteChangeReasonKey]))
        else { return }

        if reason == .oldDeviceUnavailable {
            let previous = info[AVAudioSessionRouteChangePreviousRouteKey] as? AVAudioSessionRouteDescription
            let name = previous?.outputs.first?.portName ?? "音频设备"
            if isPlayerActive() || lastUserIntentPlaying {
                player.pause()
                lastUserIntentPlaying = false
                stopProgressTimer()
                updateNowPlaying()
                persistCheckpoint()
                emit("routeLost", name: name, message: "\(name) 已断开，已暂停播放")
            }
        }
        // .newDeviceAvailable: the system moves the existing playback to the new route
        // automatically, so there is nothing to do. Polling reports the new route name.
    }

    private func handleMediaServicesReset() {
        itemStatusObservation?.invalidate()
        configureAudioSession()
        if let item = queue[safe: currentIndex] {
            let shouldPlay = lastUserIntentPlaying
            loadTrack(index: currentIndex, position: currentPosition(), autoplay: shouldPlay, finished: finished)
            _ = item
        }
        emit("error", message: "系统音频服务已重置")
    }

    private func currentOutput() -> (type: String, name: String) {
        let route = AVAudioSession.sharedInstance().currentRoute
        guard let port = route.outputs.first else {
            return ("speaker", "")
        }
        let type: String
        switch port.portType {
        case .bluetoothA2DP, .bluetoothHFP, .bluetoothLE:
            type = "bluetooth"
        case .airPlay:
            type = "airplay"
        case .headphones:
            type = "headphones"
        case .carAudio:
            type = "car"
        case .usbAudio:
            type = "usb"
        case .builtInSpeaker, .builtInReceiver:
            type = "speaker"
        default:
            type = "other"
        }
        return (type, port.portName)
    }

    // MARK: - Sleep timer

    private func setSleepTimer(minutes: Int) {
        cancelSleepInternal()
        guard minutes > 0 else {
            return
        }
        sleepMode = "minutes"
        sleepDeadline = Date().addingTimeInterval(TimeInterval(minutes * 60))
        let timer = Timer(timeInterval: 0.5, target: self, selector: #selector(sleepTick), userInfo: nil, repeats: true)
        RunLoop.main.add(timer, forMode: .common)
        sleepTimer = timer
    }

    private func cancelSleepInternal() {
        sleepTimer?.invalidate()
        sleepTimer = nil
        sleepDeadline = nil
        sleepMode = "off"
    }

    @objc private func sleepTick() {
        guard sleepMode == "minutes", let deadline = sleepDeadline else {
            return
        }
        guard Date() >= deadline else { return }
        let wasActive = isPlayerActive() || lastUserIntentPlaying
        cancelSleepInternal()
        if wasActive {
            player.pause()
            lastUserIntentPlaying = false
            interrupted = false
            stopProgressTimer()
            updateNowPlaying()
            persistCheckpoint()
        }
        emit("sleepTimerFired", message: "睡眠定时已到，已停止播放")
    }

    // MARK: - State / Now Playing / checkpoint

    private func snapshotJson() -> String {
        ensureSetup()
        let item = queue[safe: currentIndex]
        let duration = effectiveDuration()
        let rawPosition = currentPosition()
        let position = finished ? duration : rawPosition
        let status: String
        switch player.timeControlStatus {
        case .playing:
            status = "playing"
        case .waitingToPlayAtSpecifiedRate:
            status = "loading"
        default:
            status = "paused"
        }
        let output = currentOutput()
        var remaining = 0.0
        if sleepMode == "minutes", let deadline = sleepDeadline {
            remaining = max(0, deadline.timeIntervalSinceNow)
        } else if sleepMode == "chapterEnd" {
            remaining = -1.0
        }
        var dict: [String: Any] = [
            "status": item == nil ? "paused" : status,
            "bookId": item?.bookId ?? "",
            "index": item == nil ? 0 : currentIndex,
            "position": position.isFinite ? position : 0,
            "duration": duration.isFinite ? duration : 0,
            "speed": Double(speed),
            "finished": finished,
            "title": item?.title ?? "",
            "bookTitle": item?.bookTitle ?? "",
            "chapterCount": queue.count,
            "sleepMode": sleepMode,
            "sleepRemaining": remaining.isFinite ? remaining : 0,
            "outputType": output.type,
            "outputName": output.name,
            "interrupted": interrupted
        ]
        if !events.isEmpty {
            dict["events"] = events
            events.removeAll()
        }
        return jsonString(dict)
    }

    private func persistCheckpoint() {
        guard let item = queue[safe: currentIndex] else { return }
        let duration = effectiveDuration()
        let position = finished ? duration : currentPosition()
        let dict: [String: Any] = [
            "bookId": item.bookId,
            "index": currentIndex,
            "position": position.isFinite ? position : 0,
            "finished": finished,
            "updatedAt": Date().timeIntervalSince1970 * 1000.0
        ]
        defaults.set(dict, forKey: checkpointKey)
    }

    private func updateNowPlaying() {
        guard let item = queue[safe: currentIndex] else {
            if MPNowPlayingInfoCenter.default().nowPlayingInfo != nil {
                MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
            }
            return
        }
        let key = "\(item.coverPath ?? "")|\(item.bookTitle)"
        if artwork == nil || artworkKey != key {
            artwork = artworkForItem(item)
            artworkKey = key
        }
        let duration = effectiveDuration()
        let position = finished ? duration : currentPosition()
        let playing = isPlayerActive()
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: item.title,
            MPMediaItemPropertyArtist: item.bookTitle,
            MPMediaItemPropertyAlbumTitle: item.bookTitle,
            MPMediaItemPropertyPlaybackDuration: duration.isFinite ? duration : 0,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: position.isFinite ? position : 0,
            MPNowPlayingInfoPropertyPlaybackRate: playing ? Double(speed) : 0.0,
            MPNowPlayingInfoPropertyDefaultPlaybackRate: Double(speed),
            MPNowPlayingInfoPropertyIsLiveStream: false,
            MPNowPlayingInfoPropertyPlaybackQueueIndex: currentIndex,
            MPNowPlayingInfoPropertyPlaybackQueueCount: queue.count,
            MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.audio.rawValue
        ]
        if let artwork = artwork {
            info[MPMediaItemPropertyArtwork] = artwork
        }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info
        MPNowPlayingInfoCenter.default().playbackState = playing ? .playing : .paused
    }

    private func artworkForItem(_ item: QueueItem) -> MPMediaItemArtwork {
        let image: UIImage
        if let path = item.coverPath,
           let cover = loadCoverImage(path: path) {
            image = cover
        } else {
            image = placeholderArtwork(title: item.bookTitle)
        }
        return MPMediaItemArtwork(boundsSize: image.size) { _ in image }
    }

    private func loadCoverImage(path: String) -> UIImage? {
        guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil) else {
            return nil
        }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: 640,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true
        ]
        guard let cgImage = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else {
            return nil
        }
        return UIImage(cgImage: cgImage)
    }

    private func placeholderArtwork(title: String) -> UIImage {
        let size = CGSize(width: 600, height: 600)
        let renderer = UIGraphicsImageRenderer(size: size)
        return renderer.image { context in
            let cg = context.cgContext
            let colors = [
                UIColor(red: 0.13, green: 0.15, blue: 0.20, alpha: 1).cgColor,
                UIColor(red: 0.78, green: 0.53, blue: 0.28, alpha: 1).cgColor
            ] as CFArray
            if let gradient = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors, locations: [0, 1]) {
                cg.drawLinearGradient(
                    gradient,
                    start: .zero,
                    end: CGPoint(x: size.width, y: size.height),
                    options: []
                )
            }
            cg.setFillColor(UIColor.white.withAlphaComponent(0.07).cgColor)
            cg.fillEllipse(in: CGRect(x: 260, y: -160, width: 520, height: 520))
            cg.fillEllipse(in: CGRect(x: -220, y: 360, width: 520, height: 520))
            let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
            let initial = String(trimmed.prefix(1)).uppercased()
            let big = NSAttributedString(
                string: initial.isEmpty ? "听" : initial,
                attributes: [
                    .font: UIFont.systemFont(ofSize: 230, weight: .bold),
                    .foregroundColor: UIColor.white.withAlphaComponent(0.92)
                ]
            )
            let bounds = big.boundingRect(with: CGSize(width: 600, height: 320), options: [.usesLineFragmentOrigin], context: nil)
            big.draw(at: CGPoint(x: 300 - bounds.width / 2, y: 280 - bounds.height / 2))
            let footer = NSAttributedString(
                string: "POREADER · 有声书",
                attributes: [
                    .font: UIFont.systemFont(ofSize: 24, weight: .semibold),
                    .foregroundColor: UIColor.white.withAlphaComponent(0.55),
                    .kern: 2.0
                ]
            )
            footer.draw(at: CGPoint(x: 44, y: 532))
        }
    }

    // MARK: - Pickers: folder import and custom cover

    private func topViewController() -> UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let windows = scenes.flatMap { $0.windows }
        let window = windows.first(where: { $0.isKeyWindow }) ?? windows.first
        var controller = window?.rootViewController
        while let presented = controller?.presentedViewController {
            controller = presented
        }
        return controller
    }

    private func presentFolderPicker() -> String {
        guard let presenter = topViewController() else {
            return errorJson("暂时无法打开文件选择器")
        }
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [UTType.folder], asCopy: false)
        picker.delegate = self
        picker.allowsMultipleSelection = false
        // Start in the app's own Documents folder, which is visible in Files ("On My iPhone › Poreader").
        // Users can still navigate to iCloud Drive, other providers or other folders from there.
        if let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first {
            picker.directoryURL = documents
        }
        activePicker = .folder
        presenter.present(picker, animated: true)
        return okJson()
    }

    private func presentCoverFilePicker(destination: String) -> String {
        guard !destination.isEmpty else { return errorJson("封面保存路径无效") }
        guard let presenter = topViewController() else {
            return errorJson("暂时无法打开文件选择器")
        }
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [UTType.image], asCopy: false)
        picker.delegate = self
        picker.allowsMultipleSelection = false
        activePicker = .coverFile(destination: destination)
        presenter.present(picker, animated: true)
        return okJson()
    }

    private func presentPhotoPicker(destination: String) -> String {
        guard !destination.isEmpty else { return errorJson("封面保存路径无效") }
        guard let presenter = topViewController() else {
            return errorJson("暂时无法打开相册")
        }
        var config = PHPickerConfiguration(photoLibrary: .shared())
        config.filter = .images
        config.selectionLimit = 1
        let picker = PHPickerViewController(configuration: config)
        picker.delegate = self
        activePicker = .coverPhoto(destination: destination)
        presenter.present(picker, animated: true)
        return okJson()
    }

    private func sanitizedFolderName(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleaned = trimmed.replacingOccurrences(of: "/", with: "-").replacingOccurrences(of: ":", with: "-")
        return cleaned.isEmpty || cleaned == "." || cleaned == ".." ? "有声书" : cleaned
    }

    private func copyFolderInBackground(_ url: URL, securityAccess: Bool) {
        let fm = FileManager.default
        let name = sanitizedFolderName(url.lastPathComponent)
        let wrapper = dataDir
            .appendingPathComponent("Imports", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        let destination = wrapper.appendingPathComponent(name, isDirectory: true)
        DispatchQueue.global(qos: .userInitiated).async {
            defer {
                if securityAccess {
                    url.stopAccessingSecurityScopedResource()
                }
            }
            do {
                try fm.createDirectory(at: wrapper, withIntermediateDirectories: true)
                try fm.copyItem(at: url, to: destination)
                let path = destination.path
                DispatchQueue.main.async { [weak self] in
                    self?.emit("folderPicked", path: path, name: name)
                }
            } catch {
                try? fm.removeItem(at: wrapper)
                let message = error.localizedDescription
                DispatchQueue.main.async { [weak self] in
                    self?.emit("folderPickFailed", message: "复制文件夹失败：\(message)")
                }
            }
        }
    }

    private func processCoverFileInBackground(_ url: URL, destination: String, securityAccess: Bool) {
        DispatchQueue.global(qos: .userInitiated).async {
            defer {
                if securityAccess {
                    url.stopAccessingSecurityScopedResource()
                }
            }
            guard let source = CGImageSourceCreateWithURL(url as CFURL, nil) else {
                DispatchQueue.main.async { [weak self] in
                    self?.emit("coverPickFailed", message: "无法读取所选图片")
                }
                return
            }
            let ok = self.writeCoverJPEG(source: source, destination: destination)
            DispatchQueue.main.async { [weak self] in
                if ok {
                    self?.emit("coverPicked", path: destination)
                } else {
                    self?.emit("coverPickFailed", message: "封面图片处理失败")
                }
            }
        }
    }

    private func writeCoverJPEG(source: CGImageSource, destination: String) -> Bool {
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: 640,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true
        ]
        guard let cgImage = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else {
            return false
        }
        let destinationURL = URL(fileURLWithPath: destination)
        try? FileManager.default.createDirectory(
            at: destinationURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        guard let output = CGImageDestinationCreateWithURL(
            destinationURL as CFURL,
            UTType.jpeg.identifier as CFString,
            1,
            nil
        ) else {
            return false
        }
        let properties: [CFString: Any] = [kCGImageDestinationLossyCompressionQuality: 0.82]
        CGImageDestinationAddImage(output, cgImage, properties as CFDictionary)
        return CGImageDestinationFinalize(output)
    }

    // MARK: - Events and JSON helpers

    private func emit(_ type: String, path: String? = nil, name: String? = nil, message: String? = nil) {
        var event: [String: Any] = ["type": type]
        if let path = path { event["path"] = path }
        if let name = name { event["name"] = name }
        if let message = message { event["message"] = message }
        events.append(event)
        if events.count > 50 {
            events.removeFirst(events.count - 50)
        }
    }

    private func jsonString(_ object: [String: Any]) -> String {
        guard JSONSerialization.isValidJSONObject(object),
              let data = try? JSONSerialization.data(withJSONObject: object),
              let string = String(data: data, encoding: .utf8)
        else {
            return "{}"
        }
        return string
    }

    private func okJson() -> String {
        return "{\"ok\":true}"
    }

    private func errorJson(_ message: String) -> String {
        return jsonString(["ok": false, "error": message])
    }

    private func intValue(_ value: Any?) -> Int {
        if let number = value as? NSNumber { return number.intValue }
        if let value = value as? Int { return value }
        return 0
    }

    private func doubleValue(_ value: Any?) -> Double {
        if let number = value as? NSNumber { return number.doubleValue }
        if let value = value as? Double { return value }
        if let value = value as? Int { return Double(value) }
        return 0
    }

    private func boolValue(_ value: Any?) -> Bool {
        if let number = value as? NSNumber { return number.boolValue }
        if let value = value as? Bool { return value }
        return false
    }

    private func stringValue(_ value: Any?) -> String {
        if let string = value as? String { return string }
        return ""
    }

    private func uintValue(_ value: Any?) -> UInt {
        if let number = value as? NSNumber { return number.uintValue }
        if let value = value as? UInt { return value }
        if let value = value as? Int { return UInt(max(0, value)) }
        return 0
    }
}

// MARK: - Document picker

extension PoreaderPlugin: UIDocumentPickerDelegate {
    public func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let url = urls.first, let kind = activePicker else { return }
        activePicker = nil
        switch kind {
        case .folder:
            let access = url.startAccessingSecurityScopedResource()
            copyFolderInBackground(url, securityAccess: access)
        case .coverFile(let destination):
            let access = url.startAccessingSecurityScopedResource()
            processCoverFileInBackground(url, destination: destination, securityAccess: access)
        case .coverPhoto:
            break
        }
    }

    public func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        guard let kind = activePicker else { return }
        activePicker = nil
        switch kind {
        case .folder:
            emit("folderPickCancelled")
        case .coverFile:
            emit("coverPickCancelled")
        case .coverPhoto:
            break
        }
    }
}

// MARK: - Photo picker

extension PoreaderPlugin: PHPickerViewControllerDelegate {
    public func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        guard case .coverPhoto(let destination)? = activePicker else { return }
        activePicker = nil
        guard let provider = results.first?.itemProvider else {
            emit("coverPickCancelled")
            return
        }
        let imageType = UTType.image.identifier
        guard provider.hasItemConformingToTypeIdentifier(imageType) else {
            emit("coverPickFailed", message: "不支持的图片格式")
            return
        }
        provider.loadDataRepresentation(forTypeIdentifier: imageType) { [weak self] data, error in
            guard let self = self else { return }
            guard let data = data else {
                let message = error?.localizedDescription ?? "无法读取所选图片"
                DispatchQueue.main.async { self.emit("coverPickFailed", message: message) }
                return
            }
            DispatchQueue.global(qos: .userInitiated).async {
                let ok: Bool
                if let source = CGImageSourceCreateWithData(data as CFData, nil) {
                    ok = self.writeCoverJPEG(source: source, destination: destination)
                } else {
                    ok = false
                }
                DispatchQueue.main.async {
                    if ok {
                        self.emit("coverPicked", path: destination)
                    } else {
                        self.emit("coverPickFailed", message: "封面图片处理失败")
                    }
                }
            }
        }
    }
}

private extension Array {
    subscript(safe index: Int) -> Element? {
        return indices.contains(index) ? self[index] : nil
    }
}
