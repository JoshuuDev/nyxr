# Calls, cameras and screens

Noise and echo are removed on your own computer. Each person has their own volume, and
there is push to talk in Settings, under Voice. Its key works while the chat window
has focus. Calls also work where a network blocks UDP, over TCP or through a relay with
TLS, if the voice server offers that.

During a call the computer doesn't go to sleep by itself, but its screen may turn off. While
you share your screen, have your camera on or watch video, the screen stays on too. You can
still sign out and shut down.

## The voice overview

Choose **Voice overview** on the call bar. Everyone in the call has a box with their
picture or camera, and a second box for the screen they share. A box is outlined while
its person talks, and shows when they are muted or deafened. Its colour comes from their
picture. When two would look the same, one of them gets another colour of its picture.

Streams aren't watched by themselves. Their box shows a preview, a small picture that
is renewed every minute. Choose **Watch stream** on the ones you want to see, up to 10 at
once, and the cross in the corner of a box to stop. The preview also shows while the
pointer rests on **live** beside a name, and in the profile of the one who shares.

The first button above the boxes opens what you can choose:

- **Show everyone**, **Only cameras and streams** or **Only streams**
- **Recent talkers first** moves whoever began to talk last to the front, with their stream.
- **Previews of streams**
- **Sound graph behind pictures** shows how loud everyone has been in the last moments.

The last three are also in Settings, under Voice. When not all boxes fit, the page button
shows the next ones. Click a box to enlarge it and click again to go back. A double click
fills the window, or ends that.

Others get no preview of your screen unless you turn on **Preview of your own screen** in
Settings, under Voice. Then nyxr sends Fluxer a small picture of it every four minutes while
you share. Like that of the official app it isn't encrypted, not even in encrypted calls. It
is removed when you stop sharing, leave the call or quit nyxr. If that fails, for example
without a connection, Fluxer keeps it for up to a day. Nothing is sent if you turned stream
previews off in the official app. Some previews of others are encrypted, and only the official
app can open those.

## Watching

When someone has a camera on, choose **Watch cameras** on the call bar, or click the camera
beside their name.
Click a picture to enlarge it, then the grid to see everyone again. The page
button shows the next ones when not all of them fit. A screen you watch can join the grid.
Use the same buttons to float the picture or fill the window.

To watch a screen, click **live** next to a person's name. Click the speaker to mute
the stream or the percentage to change its volume. Scroll to zoom in and drag to
move around the picture.

### Several streams at once

When more than one person shares, choose **Choose streams** in the bar above the
picture, or right-click the call. Tick who you want to watch, or choose **Watch all
streams**. While you watch several, clicking **live** beside a name adds a stream too.

You can watch up to 10 at once. The page button shows the ones that don't fit. Each picture has
its own button to mute it. Right-click one for its volume or to stop only that stream.
Click a picture to enlarge it, and **Show all streams** to go back.

Each stream takes bandwidth and processor time. nyxr asks for smaller pictures while
several share the room, and only loads those you see. While one is enlarged, the
others pause, with their sound.

### On a second monitor

Choose **Pop out** above a screen or grid, or right-click the picture and choose
**Open in its own window**. Move the window to the other monitor. Double-click a
single picture or press **F** or **F11** for full screen. **Esc** leaves full screen.
Move the pointer to show the controls again.

Close the video window or choose **Bring back** above the chat to put the picture
back. **Stop watching** ends the view and leaves you in the call. If you send the
chat window to the tray, the video stays open. Next time, nyxr remembers the size
of the video window and whether it filled the screen.

## Your camera

Choose **Turn on camera** and pick a device. Your own picture is mirrored only for you.
Closing the grid leaves your camera on. Use **Turn off camera** to stop sending, then
pick again to switch devices. A lost connection turns it off. Video goes out at up to
720p and 30 frames a second.

- Linux needs a V4L2 camera with YUYV, NV12 or MJPEG, and the FFmpeg libraries below.
  Start a virtual camera in its own app first, such as OBS.
- Windows N needs the Media Feature Pack.

## Your screen

In a call, choose **Share screen** on the call bar or in its menu. Pick one screen or
window in your system's dialog. Use
**Stop sharing** to end it. While you share, a small picture above the call bar shows
what the others see. It pauses while another window has the focus. If the call
reconnects, choose again to resume sharing.

Pick the size, from 240p to 2160p, and 15, 30 or 60 frames a second before you share or
while you do. The server may set a lower limit. More of either costs more processor
time and bandwidth.

| System | Needs | Sound of your other apps |
| --- | --- | --- |
| Linux | The ScreenCast portal and PipeWire | With WirePlumber, `pw-dump` and `pw-record` |
| Windows | Windows 10 version 1903 or later | Windows 11 or Server 2022 |
| macOS | macOS 12.3 or later | macOS 13 or later |

**Include sound from other apps** sends everything your other apps play, not only the
window you picked, and never the call itself. You can turn it off without stopping the
picture. If nyxr can't be sure that the call stays out of it, it sends no sound.

## Libraries on Linux

nyxr loads these at run time, and only when they are needed:

- Calls: `libopus` and the PulseAudio client library, with PipeWire or PulseAudio.
  `pactl` lists microphones and speakers.
- Watching: FFmpeg's `libavcodec`, version 61, 62 or 63, with H.264 or VP8.
- Videos in chat: the same FFmpeg version, including `libavformat`, `libavutil` and `libswresample`.
- Sharing a screen: xdg-desktop-portal with a backend for your desktop, libsystemd,
  a PipeWire library with `pw_loop_iterate` and a source that offers shared memory.
- Sending video: `libavcodec` with libvpx, and `libswscale`.
