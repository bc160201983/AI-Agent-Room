/** @type {import('tailwindcss').Config} */
module.exports = {
  content: ['./index.html', './src/**/*.{ts,tsx}'],
  theme: {
    extend: {
      // Graphite: greys do the work. Green means live or ready, amber means it needs you, red means a problem.
      colors: {
        slate: { 100:'#ececef',200:'#dcdce0',300:'#b9b9c0',400:'#8f8f98',500:'#7d7d86',600:'#4a4a52',700:'#313137',800:'#26262a',900:'#1b1b1e',950:'#111113' },
        blue: { 100:'#f4f4f5',200:'#ececef',300:'#dcdce0',400:'#c9c9cf',500:'#d9d9de',600:'#f0f0f2',700:'#dcdce0' },
        emerald: { 200:'#a5ecd0',300:'#4fd6a1',400:'#4fd6a1',500:'#4fd6a1',600:'#4fd6a1' },
        amber: { 200:'#f5cd85',300:'#f5b84f',400:'#f5b84f',500:'#f5b84f',600:'#f5b84f' },
        red: { 200:'#f6c6c0',300:'#f3a198',400:'#f08377',500:'#f08377',600:'#c9483c' },
        well: '#111113',
      },
    },
  },
  plugins: [],
};
