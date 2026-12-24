- **The viewer's first visit loads less.** A page loads only the components it
  draws: the sign-in page is 313 kB instead of 445 kB (zstd), and a page
  without a chart no longer loads the chart library (FerroUI 0.35.7, #8211).
