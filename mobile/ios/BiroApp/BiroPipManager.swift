import Foundation
import AVFoundation
import AVKit
import UIKit

/// Native iOS / iPadOS System Picture-in-Picture Engine powered by `AVKit.AVPictureInPictureController`.
/// Hands off any live stream URL + exact playback timestamp from `WKWebView` to a real system
/// `AVPlayerLayer` + `AVPictureInPictureController`, supporting background playback, lock-screen
/// controls, ±15s skip, and seamless timestamp handback when the user restores or closes PiP.
final class BiroNativePipManager: NSObject, AVPictureInPictureControllerDelegate {
    static let shared = BiroNativePipManager()

    private var player: AVPlayer?
    private var playerLayer: AVPlayerLayer?
    private var hostView: UIView?
    private var pipController: AVPictureInPictureController?
    private var readyObservation: NSKeyValueObservation?
    private var possibleObservation: NSKeyValueObservation?
    private var pendingStart = false
    private var sessionToken: Int = 0
    private var onStateChanged: ((Bool, Double, Bool) -> Void)?

    private override init() {
        super.init()
    }

    var isSupported: Bool {
        AVPictureInPictureController.isPictureInPictureSupported()
    }

    func start(
        streamUrl: URL,
        startSec: Double,
        rate: Float,
        in containerView: UIView,
        onStateChanged: @escaping (Bool, Double, Bool) -> Void
    ) -> Bool {
        guard isSupported else { return false }

        stopInternal(notify: false)
        self.onStateChanged = onStateChanged

        // Ensure playback audio session is active (mandatory for iOS PiP)
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playback, mode: .moviePlayback, options: [])
            try session.setActive(true)
        } catch {
            // Non-fatal
        }

        let item = AVPlayerItem(url: streamUrl)
        let avPlayer = AVPlayer(playerItem: item)
        avPlayer.automaticallyWaitsToMinimizeStalling = true

        // Mount an invisible 1:1 non-zero frame host inside the active window hierarchy
        // (AVPictureInPictureController requires its AVPlayerLayer to be attached to a visible window).
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 16, height: 9))
        host.alpha = 0.01
        host.isUserInteractionEnabled = false
        containerView.addSubview(host)

        let layer = AVPlayerLayer(player: avPlayer)
        layer.frame = host.bounds
        layer.videoGravity = .resizeAspect
        host.layer.addSublayer(layer)

        guard let pip = AVPictureInPictureController(playerLayer: layer) else {
            host.removeFromSuperview()
            return false
        }
        pip.delegate = self
        if #available(iOS 14.2, *) {
            pip.canStartPictureInPictureAutomaticallyFromInline = true
        }

        self.player = avPlayer
        self.playerLayer = layer
        self.hostView = host
        self.pipController = pip
        self.pendingStart = true
        self.sessionToken += 1
        let token = self.sessionToken

        if startSec > 0.5 {
            let target = CMTime(seconds: startSec, preferredTimescale: 600)
            avPlayer.seek(to: target, toleranceBefore: .zero, toleranceAfter: .zero)
        }
        avPlayer.play()
        if rate > 0.2 && abs(rate - 1.0) > 0.02 {
            avPlayer.rate = rate
        }

        // Observe BOTH player item readiness and AVPictureInPictureController availability
        readyObservation = item.observe(\.status, options: [.initial, .new]) { [weak self] playerItem, _ in
            DispatchQueue.main.async {
                guard let self = self, self.sessionToken == token else { return }
                if playerItem.status == .failed {
                    self.stopInternal(notify: true)
                    return
                }
                self.tryStartIfReady(token: token)
            }
        }

        possibleObservation = pip.observe(\.isPictureInPicturePossible, options: [.initial, .new]) { [weak self] _, _ in
            DispatchQueue.main.async {
                guard let self = self, self.sessionToken == token else { return }
                self.tryStartIfReady(token: token)
            }
        }

        // Safety timeout: if slow HLS stream fails to become PiP-ready within 9s, clean up cleanly
        DispatchQueue.main.asyncAfter(deadline: .now() + 9.0) { [weak self] in
            guard let self = self, self.sessionToken == token, self.pendingStart else { return }
            self.pendingStart = false
            self.stopInternal(notify: true)
        }

        return true
    }

    private func tryStartIfReady(token: Int) {
        guard sessionToken == token,
              pendingStart,
              let pip = pipController else {
            return
        }
        let itemStatus = player?.currentItem?.status
        if itemStatus == .failed {
            stopInternal(notify: true)
            return
        }
        guard pip.isPictureInPicturePossible && itemStatus != .failed else { return }
        pendingStart = false
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.08) { [weak self] in
            guard let self = self, self.sessionToken == token else { return }
            self.pipController?.startPictureInPicture()
        }
    }

    func stop() {
        if let pip = pipController, pip.isPictureInPictureActive {
            pendingStart = false
            pip.stopPictureInPicture()
        } else {
            pipController?.stopPictureInPicture()
            stopInternal(notify: true)
        }
    }

    private func currentPlaybackSnapshot() -> (Double, Bool) {
        guard let p = player else { return (0, false) }
        let sec = p.currentTime().seconds
        let safeSec = sec.isFinite && sec >= 0 ? sec : 0
        let playing = p.rate > 0.01
        return (safeSec, playing)
    }

    private func stopInternal(notify: Bool) {
        let (sec, wasPlaying) = currentPlaybackSnapshot()
        let cb = onStateChanged

        sessionToken += 1
        readyObservation?.invalidate()
        readyObservation = nil
        possibleObservation?.invalidate()
        possibleObservation = nil
        pendingStart = false

        player?.pause()
        player?.replaceCurrentItem(with: nil)
        player = nil
        playerLayer?.removeFromSuperlayer()
        playerLayer = nil
        hostView?.removeFromSuperview()
        hostView = nil
        pipController?.delegate = nil
        pipController = nil
        onStateChanged = nil

        if notify {
            cb?(false, sec, wasPlaying)
        }
    }

    // MARK: - AVPictureInPictureControllerDelegate

    func pictureInPictureControllerDidStartPictureInPicture(_ pictureInPictureController: AVPictureInPictureController) {
        let (sec, playing) = currentPlaybackSnapshot()
        onStateChanged?(true, sec, playing)
    }

    func pictureInPictureController(
        _ pictureInPictureController: AVPictureInPictureController,
        failedToStartPictureInPictureWithError error: Error
    ) {
        stopInternal(notify: true)
    }

    func pictureInPictureController(
        _ pictureInPictureController: AVPictureInPictureController,
        restoreUserInterfaceForPictureInPictureStopWithCompletionHandler completionHandler: @escaping (Bool) -> Void
    ) {
        completionHandler(true)
    }

    func pictureInPictureControllerDidStopPictureInPicture(_ pictureInPictureController: AVPictureInPictureController) {
        stopInternal(notify: true)
    }
}
