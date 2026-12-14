"""Optional, bounded resource observations for decoder benchmark passes.

Counters are sampled, not an accounting of every child. NVIDIA metrics are
device-wide and cannot establish that the benchmark used a hardware decoder.
No process names, command lines, paths, PIDs or device identifiers are exported.
"""
import csv
import math
import subprocess
import threading
import time

MAX_PROCESSES = 4096
MAX_GPUS = 32
GPU_TIMEOUT = 2
GPU_FIELDS = ("compute_percent", "decode_percent", "vram_used_mib",
              "vram_total_mib", "temperature_c")
HOST_FIELDS = ("cpu_seconds", "read_bytes", "write_bytes")


def number(value):
    try:
        value = float(value)
        return value if math.isfinite(value) and value >= 0 else None
    except (ValueError, TypeError):
        return None


class Samples:
    """Constant-size summary; absent measurements remain null."""
    def __init__(self):
        self.count = 0
        self.total = 0.0
        self.maximum = None

    def add(self, value):
        value = number(value)
        if value is not None:
            self.count += 1
            self.total += value
            self.maximum = value if self.maximum is None else max(self.maximum, value)

    def summary(self):
        return {"samples": self.count,
                "mean": self.total / self.count if self.count else None,
                "max": self.maximum}


class HostSamples:
    def __init__(self):
        self.processes = {}
        self.rss = Samples()
        self.polls = 0
        self.incomplete_polls = 0
        self.limit_reached = False

    def add(self, observations, incomplete=False):
        self.polls += 1
        rss = 0
        complete = not incomplete and bool(observations)
        for key, memory, counters in observations:
            if key not in self.processes:
                if len(self.processes) >= MAX_PROCESSES:
                    self.limit_reached = True
                    complete = False
                    continue
                self.processes[key] = dict.fromkeys(HOST_FIELDS)
            if memory is None:
                complete = False
            else:
                rss += memory
            previous = self.processes[key]
            for field in HOST_FIELDS:
                value = number(counters.get(field))
                if value is not None:
                    old = previous[field]
                    previous[field] = value if old is None else max(old, value)
        if complete:
            self.rss.add(rss)
        else:
            self.incomplete_polls += 1

    def summary(self):
        counters = {}
        for field in HOST_FIELDS:
            values = [p[field] for p in self.processes.values() if p[field] is not None]
            counters[field] = {"observed_total": sum(values) if values else None,
                               "processes_observed": len(values)}
        return {"status": "sampled" if self.processes else "no_observations",
                "polls": self.polls, "incomplete_polls": self.incomplete_polls,
                "processes_observed": len(self.processes), "limit_reached": self.limit_reached,
                "summed_rss_bytes": self.rss.summary(), **counters}


def host_observations(root, psutil):
    incomplete = False
    try:
        children = root.children(recursive=True)
    except psutil.Error:
        children = []
        incomplete = True
    if len(children) >= MAX_PROCESSES:
        incomplete = True
    observations = []
    for proc in [root, *children[:MAX_PROCESSES - 1]]:
        try:
            key = (proc.pid, proc.create_time())
        except psutil.Error:
            incomplete = True
            continue
        memory = None
        counters = {}
        try:
            memory = proc.memory_info().rss
        except psutil.Error:
            incomplete = True
        try:
            cpu = proc.cpu_times()
            # Do not include children CPU in the parent's count.
            counters["cpu_seconds"] = cpu.user + cpu.system
        except psutil.Error:
            pass
        try:
            io = proc.io_counters()
            counters.update(read_bytes=io.read_bytes, write_bytes=io.write_bytes)
        except (psutil.Error, AttributeError, NotImplementedError):
            pass
        observations.append((key, memory, counters))
    return observations, incomplete


def collect_host(pid, stop, interval):
    try:
        import psutil
    except ImportError:
        return {"status": "psutil_unavailable"}
    result = HostSamples()
    try:
        root = psutil.Process(pid)
    except psutil.Error:
        return result.summary()
    while not stop.is_set():
        observations, incomplete = host_observations(root, psutil)
        result.add(observations, incomplete)
        if stop.wait(interval):
            break
    return result.summary()


class GpuSamples:
    def __init__(self):
        self.devices = {}
        self.polls = 0
        self.failed_polls = 0
        self.limit_reached = False

    def add(self, output):
        self.polls += 1
        seen = set()
        for row in csv.reader(output.splitlines(), skipinitialspace=True):
            if len(row) != 7:
                continue
            index, driver, *values = row
            if not index.isdecimal() or index in seen:
                continue
            if index not in self.devices:
                if len(self.devices) >= MAX_GPUS:
                    self.limit_reached = True
                    continue
                self.devices[index] = {
                    "driver_version": driver if len(driver) <= 32 and
                    all(c.isdigit() or c == "." for c in driver) else None,
                    "metrics": {field: Samples() for field in GPU_FIELDS}}
            seen.add(index)
            for field, value in zip(GPU_FIELDS, values):
                self.devices[index]["metrics"][field].add(value)
        if not seen:
            self.failed_polls += 1

    def summary(self):
        return {"status": "sampled" if self.devices else "no_observations",
                "scope": "device_wide_not_process_attributed",
                "polls": self.polls, "failed_polls": self.failed_polls,
                "limit_reached": self.limit_reached,
                "devices": [{"driver_version": d["driver_version"],
                             **{f: v.summary() for f, v in d["metrics"].items()}}
                            for _, d in sorted(self.devices.items(), key=lambda p: int(p[0]))]}


def collect_gpu(stop, interval):
    result = GpuSamples()
    command = ["nvidia-smi", "--query-gpu=index,driver_version,utilization.gpu,"
               "utilization.decoder,memory.used,memory.total,temperature.gpu",
               "--format=csv,noheader,nounits"]
    while not stop.is_set():
        try:
            run = subprocess.run(command, capture_output=True, text=True,
                                 errors="replace", timeout=GPU_TIMEOUT, check=False)
        except FileNotFoundError:
            return {"status": "nvidia_smi_unavailable",
                    "scope": "device_wide_not_process_attributed"}
        except (OSError, subprocess.TimeoutExpired):
            result.polls += 1
            result.failed_polls += 1
        else:
            if run.returncode == 0:
                result.add(run.stdout)
            else:
                result.polls += 1
                result.failed_polls += 1
                # A non-working driver/device need not be retried every second.
                if not result.devices:
                    break
        if stop.wait(interval):
            break
    return result.summary()


def monitored_run(command, output, host_interval=0.1, gpu_interval=1.0):
    """Sample in independent threads; retain the child exit status unchanged."""
    stop = threading.Event()
    results = {}
    threads = []
    timed_out = set()

    def observe(name, collector, *args):
        try:
            results[name] = collector(*args)
        except Exception:
            # Telemetry is diagnostic only. Do not expose paths in exception text.
            results[name] = {"status": "collector_error"}

    start = time.monotonic()
    with subprocess.Popen(command, stdout=output, stderr=subprocess.STDOUT) as child:
        try:
            for name, collector, args in (
                ("host", collect_host, (child.pid, stop, host_interval)),
                ("nvidia", collect_gpu, (stop, gpu_interval)),
            ):
                thread = threading.Thread(target=observe, args=(name, collector, *args),
                                          daemon=True)
                try:
                    thread.start()
                    threads.append((name, thread))
                except RuntimeError:
                    results[name] = {"status": "collector_start_failed"}
            exit_code = child.wait()
            elapsed = time.monotonic() - start
        except BaseException:
            child.kill()
            child.wait()
            raise
        finally:
            stop.set()
            for name, thread in threads:
                thread.join(timeout=GPU_TIMEOUT + 0.5 if name == "nvidia" else 0.5)
                if thread.is_alive():
                    timed_out.add(name)
    teardown = max(0.0, time.monotonic() - start - elapsed)

    def summary(name):
        if name in timed_out:
            return {"status": "collector_stop_timeout"}
        return results.get(name, {"status": "no_observations"})

    # A late daemon cannot replace a recorded timeout.
    return exit_code, elapsed, {
        "schema_version": 1,
        "host_interval_seconds": host_interval,
        "gpu_interval_seconds": gpu_interval,
        "monitor_teardown_seconds": teardown,
        "host": summary("host"),
        "nvidia": summary("nvidia"),
    }
