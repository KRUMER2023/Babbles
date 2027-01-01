# 100 Benchmark Sentences (M0)

Record each sentence as a separate WAV file (16 kHz mono recommended, though `babbles-bench` accepts any sample rate and resamples). Save them with a TSV manifest (`relative_path<TAB>reference_text`) and run:

```powershell
cargo run --release -p babbles-bench -- --models-dir models --manifest data/manifest.tsv --glossary data/glossary.txt
```

## Glossary Terms (for `--glossary`)

TinyASR, Silero VAD, Babbles, Rust, Cargo, Tauri, WASAPI, PipeWire, SendInput, AVX2, Zipformer, GitHub, VS Code, PowerShell, TypeScript, WebAssembly, PostgreSQL, Kubernetes, API, SHA-256

## Sentences (1–100)

1. Hey, can you send me the updated project timeline before five o'clock?
2. I am testing the new offline dictation app on Windows eleven today.
3. Let's schedule a quick call tomorrow morning to review the design.
4. Please push the latest commit to the main branch after the tests pass.
5. The weather looks great this weekend, so we might go for a hike.
6. Don't forget to back up the configuration file before making changes.
7. I think we should keep the interface simple and avoid unnecessary clutter.
8. Could you double-check the invoice total and email me a confirmation?
9. This microphone sounds much clearer when I move it slightly closer.
10. We need to fix the audio buffer overflow before moving to the next milestone.
11. TinyASR runs completely offline on the CPU with very small model files.
12. Silero VAD helps distinguish between actual speech and background noise.
13. Babbles uses Rust and Cargo to keep the audio pipeline fast and reliable.
14. The Tauri window stays on top of other apps without stealing keyboard focus.
15. On Windows, we capture microphone audio through WASAPI and copy samples into a ring buffer.
16. Later on, we can add PipeWire support for Linux desktops.
17. SendInput types Unicode characters directly into the active application window.
18. This processor supports AVX2 instructions across four physical cores.
19. The Zipformer streaming decoder produces partial text as you speak.
20. Always verify the SHA-256 checksum after downloading a model from GitHub.
21. Open VS Code and run cargo test inside the integrated terminal.
22. I prefer PowerShell scripts when automating local Windows builds.
23. We might build the settings page using plain HTML, CSS, and TypeScript.
24. WebAssembly lets the demo run directly inside a modern web browser.
25. Our backend service stores user records inside a PostgreSQL database.
26. Deploying to Kubernetes requires careful memory and CPU resource limits.
27. Check the API documentation before changing any request parameters.
28. Hold Control and Space to talk, then release the key when you finish.
29. Press Escape at any time to cancel the current recording session.
30. If the text fails to insert, click the Copy button to recover it.
31. The animated pill should settle back into a flat line during silence.
32. We want the first partial result in under five hundred milliseconds.
33. Releasing the hotkey should insert the final text within two hundred milliseconds.
34. My word error rate target on this test set is ten percent or lower.
35. Memory usage for the recognition engine should stay under two hundred megabytes.
36. Idle CPU usage needs to stay below one percent while waiting in the tray.
37. Wait a second, let me think about the best way to structure that function.
38. Actually, never mind that idea, let's stick with the original plan.
39. Good morning, team. Here is my status update for yesterday and today.
40. I finished the first draft of the technical requirements document last night.
41. Can we postpone the deployment until Monday morning?
42. Make sure the installer does not require administrator privileges.
43. Never log dictated text, audio samples, or active window titles.
44. Every message between threads should carry a unique session identifier.
45. If the user unplugs the microphone, show an error and do not crash.
46. What is the difference between beam width one and beam width four?
47. Let's compare the two English model packs on my own voice recordings.
48. I spoke three paragraphs into Notepad, Chrome, and Windows Terminal.
49. The battery is down to twenty percent, so I should plug in the charger.
50. Did you remember to pick up coffee, milk, and eggs from the store?
51. We ordered dinner from the Italian restaurant down the street.
52. My flight lands at six thirty in the evening at terminal two.
53. The meeting room is on the fourth floor right next to the elevator.
54. Thank you for the quick response and the detailed explanation.
55. Let me know if you run into any issues while testing the new build.
56. That bug only happens when the computer wakes up from sleep mode.
57. We should pin every dependency version and commit the lock file.
58. Keep all unsafe code isolated inside the platform crate with clear comments.
59. The audio callback must never allocate memory or acquire a lock.
60. Decoding always runs on a dedicated worker thread, never on the UI thread.
61. Add a toggle hotkey so I can dictate long notes without holding a key.
62. Automatically stop toggle mode after sixty seconds of complete silence.
63. Ignore any push-to-talk key press that lasts shorter than two hundred milliseconds.
64. Never send an Enter key or newline character automatically.
65. Command mode should only run actions that I explicitly defined in settings.
66. Never pass recognized speech directly into a shell or command prompt.
67. How much disk space is left on the D drive right now?
68. Install large developer tools outside the C drive whenever possible.
69. I saved the draft report inside the docs folder as a Markdown file.
70. Please review pull request number forty-two when you have a free moment.
71. The unit tests passed on the first try without a single warning.
72. We need to profile the resampler at forty-eight kilohertz to sixteen kilohertz.
73. Try running the benchmark with one, two, and four worker threads.
74. Notice how punctuation and capitalization appear in the committed text.
75. The live preview text does not need to be typed into the document.
76. Text replacements should only run on final committed words, ignoring case.
77. Whole-word matching prevents replacing parts of longer unrelated words.
78. My glossary helps the recognizer spell technical names correctly.
79. Sometimes I say a phrase quickly and expect the engine to keep up.
80. Background fan noise should not trigger the volume bars on the pill.
81. Turn on reduced motion in Windows settings to check the simplified animation.
82. When paused from the tray menu, the app should release the microphone completely.
83. An invalid settings file should fall back to defaults without losing the original.
84. The first-run wizard guides new users through mic testing and model download.
85. Check whether the target window is running as administrator before typing.
86. If the focused window changes mid-sentence, hold the text for copying.
87. Longer dictations over five hundred characters can fall back to clipboard paste.
88. Restore the previous clipboard text right after pasting finishes.
89. Let's run a thirty-minute soak test to confirm zero dropped audio samples.
90. After that, we will do an eight-hour reliability test during normal work.
91. Hello, Sarah. Did you get a chance to read the feedback from David?
92. Dr. Patel confirmed the appointment for Tuesday, January twelfth.
93. Our office is moving to 420 Market Street next month.
94. The total cost came out to forty-five dollars and eighty cents.
95. Please reply to support@example.com with your screenshot attached.
96. I will be offline from two to four in the afternoon for a workshop.
97. That sounds like a great idea; let's try it out this afternoon.
98. Honestly, this is already much faster than typing long emails by hand.
99. Once Windows works well every day, we can start planning the Linux port.
100. Everything is ready for the benchmark report and our final go decision.
