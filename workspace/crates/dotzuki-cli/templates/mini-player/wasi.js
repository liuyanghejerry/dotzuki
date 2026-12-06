function createWasi(language, memory, randomGet) {
  const environment = 'LANG=' + language + '\0'
  const view = () => new DataView(memory().buffer)
  const badFd = () => 8 // WASI EBADF. The runner has no preopened disk directories.
  return {
    environ_sizes_get(count, size) {
      view().setUint32(count, 1, true)
      view().setUint32(size, environment.length, true)
      return 0
    },
    environ_get(pointers, strings) {
      view().setUint32(pointers, strings, true)
      new Uint8Array(memory().buffer, strings, environment.length).set(
        Array.from(environment, c => c.charCodeAt(0)))
      return 0
    },
    clock_time_get(id, precision, out) {
      const ms = id === 1 && typeof performance !== 'undefined' ? performance.now() : Date.now()
      const ns = ms * 1e6
      const data = view()
      data.setUint32(out, ns >>> 0, true)
      data.setUint32(out + 4, Math.floor(ns / 4294967296), true)
      return 0
    },
    random_get: randomGet,
    fd_write(fd, iov, count, written) {
      if (fd !== 1 && fd !== 2) return badFd()
      let total = 0
      const data = view()
      for (let i = 0; i < count; i++) {
        const ptr = data.getUint32(iov + i * 8, true)
        const size = data.getUint32(iov + i * 8 + 4, true)
        console.log(String.fromCharCode(...new Uint8Array(memory().buffer, ptr, Math.min(size, 1024))))
        total += size
      }
      data.setUint32(written, total, true)
      return 0
    },
    fd_prestat_get: badFd, fd_prestat_dir_name: badFd, fd_fdstat_get: badFd,
    fd_filestat_get: badFd, fd_close: badFd, fd_read: badFd, fd_seek: badFd,
    path_open: badFd, path_filestat_get: badFd, path_create_directory: badFd,
    poll_oneoff: () => 52, sched_yield: () => 0,
    proc_exit(code) { throw new Error('Dotzuki exited (' + code + ')') },
  }
}

module.exports = { createWasi }
