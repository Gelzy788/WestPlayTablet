// Remote Screen: the tablet's side (WestPlay, GPL-3.0-or-later). Plain ES5 for older tablet browsers.
// Shows each JPEG frame from /ws as it comes; reconnects when the connection drops.
(function () {
  'use strict';
  var screen = document.getElementById('screen');
  var status = document.getElementById('status');
  var shownUrl = null;
  var frames = 0;
  var lastCount = 0;
  var info = '';

  function say(text) {
    status.textContent = text;
  }

  function show(blob) {
    var url = URL.createObjectURL(blob);
    screen.onload = function () {
      if (shownUrl && shownUrl !== url) {
        URL.revokeObjectURL(shownUrl);
      }
      shownUrl = url;
    };
    screen.src = url;
    screen.style.display = 'block';
    frames++;
  }

  function connect() {
    var scheme = location.protocol === 'https:' ? 'wss://' : 'ws://';
    var socket = new WebSocket(scheme + location.host + '/ws');
    socket.binaryType = 'blob';
    socket.onmessage = function (event) {
      if (typeof event.data === 'string') {
        var message;
        try {
          message = JSON.parse(event.data);
        } catch (e) {
          return;
        }
        if (message.type === 'hello') {
          info = message.width + '×' + message.height + ' · WestPlay ' + message.version;
          say('Connected · ' + info);
        }
        return;
      }
      show(new Blob([event.data], { type: 'image/jpeg' }));
    };
    socket.onclose = function () {
      info = '';
      say('Disconnected, reconnecting…');
      setTimeout(connect, 1000);
    };
  }

  // Frames per second, once a second.
  setInterval(function () {
    if (info) {
      say(info + ' · ' + (frames - lastCount) + ' fps');
    }
    lastCount = frames;
  }, 1000);

  connect();
})();
