// The globe page's theme, from its address (globe.html?dark=1 or ?dark=0: GlobeLink.PageFor), put on <html>
// before the body is parsed, so a light page never shows the dark background first. globe.js starts from it
// (its clear colour too); later changes come as {"type":"theme"} messages.
document.documentElement.className = new URLSearchParams(location.search).get('dark') === '0' ? 'light' : 'dark';
