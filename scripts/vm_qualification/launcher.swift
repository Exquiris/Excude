import Foundation
import Virtualization

// Qualification only. No host sharing, network device, disk, or socket device.
final class GuestController: NSObject, VZVirtualMachineDelegate {
    let machine: VZVirtualMachine
    var stopping = false
    var signalSource: DispatchSourceSignal?

    init(kernel: URL, initrd: URL) throws {
        let loader = VZLinuxBootLoader(kernelURL: kernel)
        loader.initialRamdiskURL = initrd
        loader.commandLine = "console=hvc0 rdinit=/init panic=-1 quiet"
        let config = VZVirtualMachineConfiguration()
        config.bootLoader = loader
        config.cpuCount = 2
        config.memorySize = 512 * 1024 * 1024
        config.networkDevices = []
        config.storageDevices = []
        config.directorySharingDevices = []
        config.socketDevices = []
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = VZFileHandleSerialPortAttachment(
            fileHandleForReading: .standardInput, fileHandleForWriting: .standardOutput)
        config.serialPorts = [serial]
        try config.validate()
        machine = VZVirtualMachine(configuration: config)
        super.init()
        machine.delegate = self
    }

    func start() {
        signal(SIGTERM, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
        source.setEventHandler { [weak self] in self?.stop() }
        source.resume()
        signalSource = source
        machine.start { result in
            switch result {
            case .success: fputs("VM_STARTED\n", stderr)
            case .failure(let error):
                fputs("VM_START_FAILED: \(error)\n", stderr)
                exit(1)
            }
        }
    }

    func stop() {
        if stopping { return }
        stopping = true
        machine.stop { error in
            if let error = error {
                fputs("VM_STOP_FAILED: \(error)\n", stderr)
                exit(1)
            }
            fputs("VM_STOP_CONFIRMED\n", stderr)
            exit(0)
        }
    }
    func guestDidStop(_ virtualMachine: VZVirtualMachine) {
        fputs("VM_GUEST_STOPPED\n", stderr)
        exit(0)
    }
    func virtualMachine(_ virtualMachine: VZVirtualMachine, didStopWithError error: Error) {
        fputs("VM_STOP_ERROR: \(error)\n", stderr)
        exit(1)
    }
}

guard CommandLine.arguments.count == 3 else {
    fputs("usage: launcher KERNEL INITRD\n", stderr)
    exit(2)
}
do {
    let controller = try GuestController(
        kernel: URL(fileURLWithPath: CommandLine.arguments[1]),
        initrd: URL(fileURLWithPath: CommandLine.arguments[2]))
    controller.start()
    withExtendedLifetime(controller) { RunLoop.main.run() }
} catch {
    fputs("VM_CONFIG_FAILED: \(error)\n", stderr)
    exit(1)
}
