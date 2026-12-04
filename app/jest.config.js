module.exports = {
  preset: '@react-native/jest-preset',
  // Bibliotheken, die als ES-Module ausgeliefert werden, ebenfalls übersetzen
  transformIgnorePatterns: [
    'node_modules/(?!((jest-)?react-native|@react-native(-community)?|react-native-(gesture-handler|reanimated|worklets|safe-area-context|svg))/)',
  ],
  setupFiles: ['./jest.setup.js'],
};
