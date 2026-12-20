package app.oopbot.ui.files

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import app.oopbot.R
import app.oopbot.ui.components.DialogConfirm
import app.oopbot.ui.components.OopbotDialog
import app.oopbot.ui.settings.copyToClipboard
import app.oopbot.ui.theme.OopbotFonts
import app.oopbot.ui.theme.OopbotTokens
import app.oopbot.ui.theme.oopbotColors
import app.oopbot.ui.workspace.TabAction
import app.oopbot.workspace.FileTab
import app.oopbot.workspace.SaveOutcome
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * The editor's dialog state for one open file: discard and close confirmations while the draft is dirty,
 * the overwrite-or-reload conflict dialog when the file changed since it was read, and a save failure.
 * [onClose] closes the tab once a dirty draft is confirmed discarded.
 */
internal class FileEditorUi(
  private val file: FileTab,
  private val scope: CoroutineScope,
  private val onClose: () -> Unit,
) {
  private var confirmDiscard by mutableStateOf(false)
  private var confirmClose by mutableStateOf(false)
  private var conflict by mutableStateOf(false)
  private var saveError by mutableStateOf<String?>(null)

  fun save(force: Boolean = false) {
    scope.launch {
      when (val outcome = file.save(force)) {
        SaveOutcome.Saved -> conflict = false
        SaveOutcome.Conflict -> conflict = true
        is SaveOutcome.Failed -> saveError = outcome.message
      }
    }
  }

  /** Discard asks first while the draft is dirty; a clean draft just leaves edit mode. */
  fun discard() {
    if (file.dirty) confirmDiscard = true else file.discardEdit()
  }

  /** Close asks first while the draft is dirty; otherwise the tab closes straight away. */
  fun close() {
    if (file.dirty) confirmClose = true else onClose()
  }

  @Composable
  fun Dialogs() {
    if (confirmDiscard) DiscardDialog { confirmDiscard = false }
    if (confirmClose) {
      DiscardDialog {
        confirmClose = false
        onClose()
      }
    }
    if (conflict) ConflictDialog()
    saveError?.let { message -> SaveErrorDialog(message) }
  }

  @Composable
  private fun DiscardDialog(onConfirmed: () -> Unit) {
    OopbotDialog(
      title = stringResource(R.string.file_discard_title),
      text = stringResource(R.string.file_discard_note, file.name),
      confirm = DialogConfirm(stringResource(R.string.file_discard), {
        file.discardEdit()
        onConfirmed()
      }, destructive = true),
      dismissLabel = stringResource(R.string.files_cancel),
      onDismiss = {
        confirmDiscard = false
        confirmClose = false
      },
    )
  }

  @Composable
  private fun ConflictDialog() {
    OopbotDialog(
      title = stringResource(R.string.file_conflict_title),
      text = stringResource(R.string.file_conflict_note, file.name),
      confirm = DialogConfirm(stringResource(R.string.file_overwrite), { save(force = true) }, destructive = true),
      dismissLabel = stringResource(R.string.file_reload),
      onDismiss = {
        conflict = false
        file.discardEdit()
        scope.launch { file.reload() }
      },
    )
  }

  @Composable
  private fun SaveErrorDialog(message: String) {
    OopbotDialog(
      title = stringResource(R.string.file_save_failed),
      text = message,
      confirm = DialogConfirm(stringResource(R.string.files_close), { saveError = null }),
      dismissLabel = stringResource(R.string.files_cancel),
      onDismiss = { saveError = null },
    )
  }
}

/** The file bar's editor controls: whether editing is offered, and the actions while it runs. */
internal class EditorBar(private val file: FileTab, val editable: Boolean, private val editor: FileEditorUi) {
  val editing: Boolean get() = file.editing
  val dirty: Boolean get() = file.dirty
  val saving: Boolean get() = file.saving
  val onEdit: () -> Unit = file::startEdit
  val onSave: () -> Unit = { editor.save() }
  val onDiscard: () -> Unit = editor::discard
}

/** One small pill action of the file bar: Edit, or Save and Discard while editing. */
@Composable
internal fun BarAction(label: String, onClick: () -> Unit, enabled: Boolean = true, emphasized: Boolean = false) {
  val colors = oopbotColors
  Text(
    text = label,
    modifier = Modifier
      .background(if (emphasized && enabled) colors.accentSoft else Color.Transparent, CircleShape)
      .clickable(enabled = enabled, onClick = onClick)
      .padding(horizontal = OopbotTokens.Spacing.s12, vertical = OopbotTokens.Spacing.s4),
    color = when {
      !enabled -> colors.foregroundExtraMuted
      emphasized -> colors.accent
      else -> colors.foregroundMuted
    },
    fontSize = OopbotTokens.FontSize.sm,
    fontWeight = FontWeight.SemiBold,
  )
}

/**
 * The editor: the draft in the code font, scrolling both ways so long lines keep their shape. Plain text —
 * highlighting a moving draft is a later refinement; the read view keeps the colours.
 */
@Composable
internal fun EditorView(draft: String, onDraft: (String) -> Unit, modifier: Modifier) {
  val colors = oopbotColors
  val style = LocalTextStyle.current.copy(
    color = colors.foreground,
    fontFamily = OopbotFonts.mono,
    fontSize = OopbotTokens.FontSize.code,
    lineHeight = OopbotTokens.LineHeight.code,
    textDirection = TextDirection.Ltr,
  )
  BasicTextField(
    value = draft,
    onValueChange = onDraft,
    modifier = modifier
      .fillMaxSize()
      .verticalScroll(rememberScrollState())
      .horizontalScroll(rememberScrollState())
      .padding(horizontal = OopbotTokens.Spacing.s16, vertical = OopbotTokens.Spacing.s8),
    textStyle = style,
    cursorBrush = SolidColor(colors.accent),
  )
}

/** A file tab's sheet actions: select text while the source shows, copy path, and close (asking while dirty). */
@Composable
internal fun fileTabActions(
  file: FileTab,
  editor: FileEditorUi,
  fullPath: String,
  sourceShown: Boolean,
  selectionMode: Boolean,
  onToggleSelection: () -> Unit,
): List<TabAction> {
  val context = LocalContext.current
  return buildList {
    if (sourceShown) {
      add(
        TabAction(
          label = if (selectionMode) R.string.file_done_selecting else R.string.file_select_text,
          icon = if (selectionMode) R.drawable.ic_lucide_check else R.drawable.ic_lucide_file_text,
          onClick = onToggleSelection,
        ),
      )
    }
    add(
      TabAction(R.string.file_copy_path, R.drawable.ic_lucide_copy, {
        copyToClipboard(context, file.name, fullPath)
      }),
    )
    add(TabAction(R.string.file_close, R.drawable.ic_lucide_x, { editor.close() }, destructive = true))
  }
}
