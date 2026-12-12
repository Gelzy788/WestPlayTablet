// Remote Screen: the tablet's side (WestPlay, GPL-3.0-or-later). Built into westplay.exe.
// Plain ES5, no build step: Huawei Browser on Android 10 and a weak tablet (Huawei MatePad T8, 2 GB RAM).
//
// - /ws sends {"type":"hello",...} first, then each frame as a binary JPEG.
// - Only the newest frame is decoded and drawn (in requestAnimationFrame); older ones are dropped unseen.
// - Reconnects by itself, waiting 1, 2, 4, 8, 10, 10… seconds; a veil says so over the last frame.
// - First tap: fullscreen, and a silent looping video that keeps the screen on (Wake Lock needs https).
// - Triple tap in the top-left corner: debug overlay (fps, frame size, connection).
(function () {
  'use strict';

  var canvas = document.getElementById('screen');
  var context = canvas.getContext('2d', { alpha: false }) || canvas.getContext('2d');
  var veil = document.getElementById('veil');
  var debug = document.getElementById('debug');
  var wakeVideo = document.getElementById('wake');

  var canBitmap = typeof window.createImageBitmap === 'function';

  // ---------------------------------------------------------------------------------------------
  // Geometry

  // Where a frame of frameW×frameH goes on a view of viewW×viewH (both in CSS pixels): scaled to fit whole, aspect
  // kept, centred (letterbox or pillarbox). The one place this is worked out: drawing uses it, and touches (stage 4)
  // go back through it: frameX = (clientX - x) / scale, frameY = (clientY - y) / scale.
  function fitFrame(frameW, frameH, viewW, viewH) {
    if (!(frameW > 0 && frameH > 0 && viewW > 0 && viewH > 0)) {
      return { x: 0, y: 0, width: 0, height: 0, scale: 0 };
    }
    var scale = Math.min(viewW / frameW, viewH / frameH);
    var width = frameW * scale;
    var height = frameH * scale;
    return { x: (viewW - width) / 2, y: (viewH - height) / 2, width: width, height: height, scale: scale };
  }

  // A point on the page (CSS pixels, as touch and pointer events give it) in the frame's pixels, or null outside it.
  function toFrame(clientX, clientY) {
    var place = view.place;
    if (!place.scale) {
      return null;
    }
    var x = (clientX - place.x) / place.scale;
    var y = (clientY - place.y) / place.scale;
    if (x < 0 || y < 0 || x > view.frameW || y > view.frameH) {
      return null;
    }
    return { x: x, y: y };
  }

  var view = {
    cssW: 0, cssH: 0, // the canvas in CSS pixels
    ratio: 1, // canvas pixels per CSS pixel
    frameW: 0, frameH: 0, // the last frame drawn
    place: fitFrame(0, 0, 0, 0),
  };

  // Matches the canvas to the window. Resizing clears it: the last frame is drawn again.
  function resize() {
    var cssW = window.innerWidth || document.documentElement.clientWidth;
    var cssH = window.innerHeight || document.documentElement.clientHeight;
    // At most 2 canvas pixels per CSS pixel: more costs the weak GPU for nothing (the frames are 1024 wide).
    var ratio = Math.min(window.devicePixelRatio || 1, 2);
    if (cssW === view.cssW && cssH === view.cssH && ratio === view.ratio) {
      return;
    }
    view.cssW = cssW;
    view.cssH = cssH;
    view.ratio = ratio;
    canvas.style.width = cssW + 'px';
    canvas.style.height = cssH + 'px';
    canvas.width = Math.round(cssW * ratio);
    canvas.height = Math.round(cssH * ratio);
    view.place = fitFrame(view.frameW, view.frameH, cssW, cssH);
    if (lastBlob) {
      decodeLatest(lastBlob);
    }
  }

  // ---------------------------------------------------------------------------------------------
  // Frames: decode the newest, draw it on the next animation frame, free it at once.

  var lastBlob = null; // the newest frame received (kept to draw again after a resize)
  var waiting = null; // a frame received while another was decoding: only the newest is kept
  var decoding = false;
  var ready = null; // decoded, waiting for the next animation frame: { image, release }
  var drawQueued = false;

  var stats = { drawn: 0, received: 0, skipped: 0, bytes: 0, fps: 0, inFps: 0, lastDrawn: 0, lastReceived: 0 };

  function receive(blob) {
    lastBlob = blob;
    stats.received++;
    stats.bytes = blob.size;
    decodeLatest(blob);
  }

  function decodeLatest(blob) {
    if (decoding) {
      if (waiting) {
        stats.skipped++;
      }
      waiting = blob;
      return;
    }
    decoding = true;
    decode(blob, decoded);
  }

  function decoded(frame) {
    decoding = false;
    if (frame) {
      if (ready) {
        // Never drawn: a newer one replaces it.
        ready.release();
        stats.skipped++;
      }
      ready = frame;
      queueDraw();
    }
    if (waiting) {
      var next = waiting;
      waiting = null;
      decodeLatest(next);
    }
  }

  // Decodes `blob` into { image, width, height, release } and calls back with it (null if it isn't a picture).
  function decode(blob, done) {
    if (canBitmap) {
      window.createImageBitmap(blob).then(
        function (bitmap) {
          done({
            image: bitmap,
            width: bitmap.width,
            height: bitmap.height,
            release: function () {
              if (bitmap.close) {
                bitmap.close();
              }
            },
          });
        },
        function () {
          // Some builds can't make bitmaps from a Blob: the <img> way from now on.
          canBitmap = false;
          decode(blob, done);
        }
      );
      return;
    }
    var url = URL.createObjectURL(blob);
    var image = new Image();
    var finished = false;
    function release() {
      if (!finished) {
        finished = true;
        URL.revokeObjectURL(url);
        image.onload = image.onerror = null;
        image.src = '';
      }
    }
    image.onload = function () {
      done({ image: image, width: image.naturalWidth, height: image.naturalHeight, release: release });
    };
    image.onerror = function () {
      release();
      done(null);
    };
    image.src = url;
  }

  function queueDraw() {
    if (!drawQueued) {
      drawQueued = true;
      window.requestAnimationFrame(draw);
    }
  }

  function draw() {
    drawQueued = false;
    var frame = ready;
    ready = null;
    if (!frame) {
      return;
    }
    if (frame.width !== view.frameW || frame.height !== view.frameH) {
      view.frameW = frame.width;
      view.frameH = frame.height;
      view.place = fitFrame(view.frameW, view.frameH, view.cssW, view.cssH);
    }
    var place = view.place;
    var ratio = view.ratio;
    // The bars around the frame stay black: clear the whole canvas (a letterbox may have moved).
    context.fillStyle = '#000';
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.imageSmoothingEnabled = true;
    context.drawImage(
      frame.image,
      Math.round(place.x * ratio),
      Math.round(place.y * ratio),
      Math.round(place.width * ratio),
      Math.round(place.height * ratio)
    );
    frame.release();
    stats.drawn++;
  }

  // ---------------------------------------------------------------------------------------------
  // Connection

  var socket = null;
  var connected = false;
  var retryDelay = 1000;
  var retryTimer = 0;
  var connection = 'connecting'; // shown in the debug overlay
  var hello = null;

  function connect() {
    retryTimer = 0;
    connection = 'connecting';
    var scheme = location.protocol === 'https:' ? 'wss://' : 'ws://';
    var ws;
    try {
      ws = new WebSocket(scheme + location.host + '/ws');
    } catch (e) {
      lost();
      return;
    }
    socket = ws;
    ws.binaryType = 'blob';
    ws.onopen = function () {
      if (ws !== socket) {
        return;
      }
      connected = true;
      connection = 'connected';
      retryDelay = 1000;
      showVeil(false);
    };
    ws.onmessage = function (event) {
      if (ws !== socket) {
        return;
      }
      if (typeof event.data === 'string') {
        try {
          var message = JSON.parse(event.data);
          if (message && message.type === 'hello') {
            hello = message;
          }
        } catch (e) {
          // Not ours: ignored.
        }
        return;
      }
      receive(event.data instanceof Blob ? event.data : new Blob([event.data], { type: 'image/jpeg' }));
    };
    ws.onclose = ws.onerror = function () {
      if (ws === socket) {
        lost();
      }
    };
  }

  // The connection dropped (or never came): veil over the last frame, try again later, each time waiting longer.
  function lost() {
    if (socket) {
      socket.onopen = socket.onmessage = socket.onclose = socket.onerror = null;
      try {
        socket.close();
      } catch (e) {
        // Already closed.
      }
      socket = null;
    }
    connected = false;
    showVeil(true);
    if (retryTimer) {
      return;
    }
    connection = 'retry in ' + retryDelay / 1000 + ' s';
    retryTimer = window.setTimeout(connect, retryDelay);
    retryDelay = Math.min(retryDelay * 2, 10000);
  }

  // Back from the background or the network back: try now rather than at the end of the wait.
  function retryNow() {
    if (!connected && retryTimer) {
      window.clearTimeout(retryTimer);
      retryTimer = 0;
      connect();
    }
  }

  function showVeil(shown) {
    veil.className = shown ? '' : 'off';
  }

  // ---------------------------------------------------------------------------------------------
  // Fullscreen and keeping the screen on (both need a tap first)

  function fullscreenElement() {
    return document.fullscreenElement || document.webkitFullscreenElement || null;
  }

  function enterFullscreen() {
    if (fullscreenElement()) {
      return;
    }
    var root = document.documentElement;
    var request = root.requestFullscreen || root.webkitRequestFullscreen;
    if (!request) {
      return;
    }
    try {
      var result = request.call(root, { navigationUI: 'hide' });
      if (result && result.then) {
        result.then(lockLandscape, function () {});
      } else {
        lockLandscape();
      }
    } catch (e) {
      // Not allowed here: carries on in the window.
    }
  }

  function lockLandscape() {
    try {
      if (screen.orientation && screen.orientation.lock) {
        screen.orientation.lock('landscape').then(null, function () {});
      }
    } catch (e) {
      // Not supported.
    }
  }

  var wakeLock = null;

  function keepAwake() {
    // The real thing where it's allowed (https or localhost)...
    if (navigator.wakeLock && navigator.wakeLock.request && window.isSecureContext && !wakeLock) {
      navigator.wakeLock.request('screen').then(
        function (lock) {
          wakeLock = lock;
          lock.addEventListener('release', function () {
            wakeLock = null;
          });
        },
        function () {}
      );
    }
    // ...and the video either way: a page served over http on the local network isn't allowed Wake Lock.
    if (wakeVideo.paused) {
      wakeVideo.muted = true;
      var played = wakeVideo.play();
      if (played && played.then) {
        played.then(null, function () {});
      }
    }
  }

  // Each tap: back into fullscreen if left (the system's back gesture leaves it), the video going again.
  function onGesture() {
    enterFullscreen();
    keepAwake();
  }

  // ---------------------------------------------------------------------------------------------
  // Debug overlay: three taps in the top-left corner within a second.

  var CORNER = 90; // CSS pixels
  var cornerTaps = [];

  function cornerTap(x, y) {
    if (x > CORNER || y > CORNER) {
      cornerTaps.length = 0;
      return;
    }
    var now = Date.now();
    cornerTaps.push(now);
    while (cornerTaps.length && now - cornerTaps[0] > 1000) {
      cornerTaps.shift();
    }
    if (cornerTaps.length >= 3) {
      cornerTaps.length = 0;
      debug.className = debug.className ? '' : 'on';
      updateDebug();
    }
  }

  function updateDebug() {
    if (!debug.className) {
      return;
    }
    var lines = [
      'FPS        ' + stats.fps + ' drawn, ' + stats.inFps + ' received',
      'Frame      ' + (stats.bytes / 1024).toFixed(1) + ' KB, ' + view.frameW + '×' + view.frameH,
      'Connection ' + connection,
      'Skipped    ' + stats.skipped,
      'Screen     ' + view.cssW + '×' + view.cssH + ' @' + view.ratio + (fullscreenElement() ? ', fullscreen' : ''),
      'Decoder    ' + (canBitmap ? 'createImageBitmap' : '<img>'),
      'Awake      ' + (wakeLock ? 'wake lock' : wakeVideo.paused ? 'off (tap)' : 'video'),
    ];
    if (hello) {
      lines.push('Server     WestPlay ' + hello.version + ', ' + hello.width + '×' + hello.height);
    }
    debug.textContent = lines.join('\n');
  }

  window.setInterval(function () {
    stats.fps = stats.drawn - stats.lastDrawn;
    stats.inFps = stats.received - stats.lastReceived;
    stats.lastDrawn = stats.drawn;
    stats.lastReceived = stats.received;
    updateDebug();
  }, 1000);

  // ---------------------------------------------------------------------------------------------
  // Input: no browser gestures; taps only for the above (touches go to WestPlay in stage 4).

  function blocked(event) {
    if (event.cancelable) {
      event.preventDefault();
    }
  }

  var passiveNo = false;
  try {
    var options = Object.defineProperty({}, 'passive', {
      get: function () {
        passiveNo = { passive: false };
        return false;
      },
    });
    window.addEventListener('test', null, options);
    window.removeEventListener('test', null, options);
  } catch (e) {
    passiveNo = false;
  }

  // No scrolling, pull-to-refresh, pinch zoom or double-tap zoom.
  document.addEventListener('touchmove', blocked, passiveNo);
  document.addEventListener('gesturestart', blocked, passiveNo);
  document.addEventListener('contextmenu', blocked);
  document.addEventListener('selectstart', blocked);
  document.addEventListener('dragstart', blocked);

  // touchend and mousedown count as a user's gesture, as fullscreen and play() need.
  var lastTouch = 0;
  document.addEventListener(
    'touchend',
    function (event) {
      lastTouch = Date.now();
      var touch = event.changedTouches && event.changedTouches[0];
      if (touch) {
        cornerTap(touch.clientX, touch.clientY);
      }
      onGesture();
      // No emulated mouse events or click after a touch (nor a double-tap zoom).
      blocked(event);
    },
    passiveNo
  );
  document.addEventListener('mousedown', function (event) {
    if (Date.now() - lastTouch < 800) {
      return;
    }
    cornerTap(event.clientX, event.clientY);
    onGesture();
  });

  window.addEventListener('resize', resize);
  window.addEventListener('orientationchange', function () {
    // Some browsers report the new size only a moment later.
    window.setTimeout(resize, 300);
  });
  document.addEventListener('fullscreenchange', resize);
  document.addEventListener('webkitfullscreenchange', resize);
  document.addEventListener('visibilitychange', function () {
    if (!document.hidden) {
      retryNow();
      // The system lets go of a wake lock and pauses the video in the background.
      if (wakeVideo.played && wakeVideo.played.length) {
        keepAwake();
      }
    }
  });
  window.addEventListener('online', retryNow);
  window.addEventListener('pageshow', retryNow);

  // For stage 4 and the console.
  window.WestPlayRemote = { fitFrame: fitFrame, toFrame: toFrame, view: view, stats: stats };

  resize();
  connect();
})();
