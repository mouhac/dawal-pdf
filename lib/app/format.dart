// Petites fonctions de mise en forme en français (sans dépendance externe).

const _months = [
  'janv.',
  'févr.',
  'mars',
  'avr.',
  'mai',
  'juin',
  'juil.',
  'août',
  'sept.',
  'oct.',
  'nov.',
  'déc.',
];

String formatOpened(int unixSeconds) {
  final d = DateTime.fromMillisecondsSinceEpoch(unixSeconds * 1000);
  final now = DateTime.now();
  final today = DateTime(now.year, now.month, now.day);
  final day = DateTime(d.year, d.month, d.day);
  final hm = '${d.hour.toString().padLeft(2, '0')}:${d.minute.toString().padLeft(2, '0')}';
  if (day == today) return 'Aujourd\'hui, $hm';
  if (day == today.subtract(const Duration(days: 1))) return 'Hier, $hm';
  final y = d.year == now.year ? '' : ' ${d.year}';
  return '${d.day} ${_months[d.month - 1]}$y';
}

String formatSize(int bytes) {
  if (bytes < 1024) return '$bytes o';
  if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(0)} Ko';
  final mo = bytes / (1024 * 1024);
  return '${mo.toStringAsFixed(mo < 10 ? 1 : 0).replaceAll('.', ',')} Mo';
}

String baseName(String path) => path.split(RegExp(r'[\\/]')).last;
