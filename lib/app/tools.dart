import 'package:material_ui/material_ui.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';

/// Outils disponibles (ou prévus) dans Dawal PDF.
enum ToolKind {
  merge,
  split,
  edit,
  organize,
  fillSign,
  compress,
  create,
  export,
  protect,
  ocr,
  watermark,
  compare,
}

class ToolInfo {
  const ToolInfo({
    required this.kind,
    required this.title,
    required this.description,
    required this.icon,
    required this.color,
    this.available = false,
  });

  final ToolKind kind;
  final String title;
  final String description;
  final IconData icon;
  final Color color;

  /// `false` : affiché avec le badge « Bientôt », pas encore cliquable.
  final bool available;
}

const tools = <ToolInfo>[
  ToolInfo(
    kind: ToolKind.merge,
    title: 'Fusionner des fichiers',
    description: 'Combiner plusieurs PDF en un seul document, dans l\'ordre de votre choix.',
    icon: LucideIcons.combine,
    color: Color(0xFF8B7CF6),
    available: true,
  ),
  ToolInfo(
    kind: ToolKind.split,
    title: 'Diviser un PDF',
    description: 'Découper un document par plages de pages ou par paquets de N pages.',
    icon: LucideIcons.scissors,
    color: Color(0xFF39B5A4),
    available: true,
  ),
  ToolInfo(
    kind: ToolKind.edit,
    title: 'Modifier un PDF',
    description: 'Texte, polices, gras, souligné, surlignage, coloriage, formes, tableaux, signatures et images.',
    icon: LucideIcons.squarePen,
    color: Color(0xFFE5483B),
    available: true,
  ),
  ToolInfo(
    kind: ToolKind.organize,
    title: 'Organiser les pages',
    description: 'Supprimer, faire pivoter, extraire, insérer ou réorganiser des pages.',
    icon: LucideIcons.layoutGrid,
    color: Color(0xFF6CC24A),
    available: true,
  ),
  ToolInfo(
    kind: ToolKind.fillSign,
    title: 'Remplir et signer',
    description: 'Dessiner, saisir ou importer votre signature, remplir du texte et annoter.',
    icon: LucideIcons.signature,
    color: Color(0xFFB678F0),
    available: true,
  ),
  ToolInfo(
    kind: ToolKind.compress,
    title: 'Compresser un PDF',
    description: 'Réduire la taille du fichier pour l\'envoyer plus facilement.',
    icon: LucideIcons.fileArchive,
    color: Color(0xFFF2A33A),
    available: true,
  ),
  ToolInfo(
    kind: ToolKind.create,
    title: 'Créer un PDF',
    description: 'Atelier visuel complet : texte riche, tableaux, formes, coloriage, images et signatures.',
    icon: LucideIcons.filePlus,
    color: Color(0xFFE5483B),
    available: true,
  ),
  ToolInfo(
    kind: ToolKind.export,
    title: 'Exporter un PDF',
    description: 'Convertir en Word (.docx), Excel (.xlsx), images (PNG/JPEG), HTML, Markdown ou texte.',
    icon: LucideIcons.fileOutput,
    color: Color(0xFF4EA1FF),
    available: true,
  ),
  ToolInfo(
    kind: ToolKind.protect,
    title: 'Protéger un PDF',
    description: 'Ajouter un mot de passe et limiter l\'impression ou la copie.',
    icon: LucideIcons.lockKeyhole,
    color: Color(0xFF9AA0AA),
    available: true,
  ),
  ToolInfo(
    kind: ToolKind.ocr,
    title: 'Reconnaître le texte (OCR)',
    description: 'Rendre un document scanné consultable, copiable ou modifiable (français, arabe).',
    icon: LucideIcons.scanText,
    color: Color(0xFF2FB1D6),
    available: true,
  ),
  ToolInfo(
    kind: ToolKind.watermark,
    title: 'Filigrane et numéros',
    description: 'Ajouter un filigrane, un en-tête, un pied de page ou des numéros de page.',
    icon: LucideIcons.stamp,
    color: Color(0xFFE3679A),
  ),
  ToolInfo(
    kind: ToolKind.compare,
    title: 'Comparer des fichiers',
    description: 'Repérer les différences entre deux versions d\'un PDF.',
    icon: LucideIcons.gitCompare,
    color: Color(0xFF7BA4F5),
  ),
];

ToolInfo toolInfo(ToolKind kind) => tools.firstWhere((t) => t.kind == kind);

/// Les six outils mis en avant sur la page d'accueil.
const recommendedTools = [
  ToolKind.merge,
  ToolKind.split,
  ToolKind.edit,
  ToolKind.organize,
  ToolKind.fillSign,
  ToolKind.compress,
];
