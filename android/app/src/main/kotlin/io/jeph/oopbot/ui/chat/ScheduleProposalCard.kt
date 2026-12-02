package io.jeph.oopbot.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.jeph.oopbot.R
import io.jeph.oopbot.agent.UiAnswer
import io.jeph.oopbot.core.model.MisfirePolicy
import io.jeph.oopbot.core.model.OverlapPolicy
import io.jeph.oopbot.core.model.ScheduleProposalUi
import io.jeph.oopbot.core.model.ScheduleSpec
import io.jeph.oopbot.ui.components.PillButton
import io.jeph.oopbot.ui.components.PillTone
import io.jeph.oopbot.ui.schedules.ScheduleFormat
import io.jeph.oopbot.ui.sidebar.rememberFolderNames
import io.jeph.oopbot.ui.theme.OopbotTokens
import io.jeph.oopbot.ui.theme.oopbotColors
import java.time.ZoneId

private const val SECONDS_PER_MINUTE = 60

/**
 * Structured approval card rendered above the composer when the agent invokes `propose_schedule`.
 *
 * Uses [CardLayout] with `answersScroll = true` so long prompts scroll cleanly while Reject and Allow remain visible.
 */
@Composable
internal fun ScheduleProposalCard(
  proposal: ScheduleProposalUi,
  header: @Composable () -> Unit,
  askerRoom: Int,
  onAnswer: (UiAnswer) -> Unit,
  modifier: Modifier,
) {
  CardLayout(
    header = header,
    askerRoom = askerRoom,
    answers = { ScheduleProposalDetails(proposal) },
    buttons = {
      ScheduleProposalButtons(
        onReject = { onAnswer(UiAnswer.Confirmed(false)) },
        onAllow = { onAnswer(UiAnswer.Confirmed(true)) },
      )
    },
    answersScroll = true,
    modifier = modifier,
  )
}

@Composable
private fun ScheduleProposalDetails(proposal: ScheduleProposalUi) {
  val context = LocalContext.current
  val spacing = OopbotTokens.Spacing
  val folders = rememberFolderNames()
  val zone = runCatching { ZoneId.of(proposal.timezone) }.getOrElse { ZoneId.systemDefault() }
  val nowMillis = remember(proposal) { System.currentTimeMillis() }
  val formattedSpec = ScheduleFormat.formatProposalSpec(
    proposal = proposal,
    resources = context.resources,
    nowMillis = nowMillis,
    zoneId = zone,
  )
  val subtitle = formattedSpec + stringResource(R.string.separator_dot) + folders.name(proposal.cwd)

  Column(
    modifier = Modifier
      .fillMaxWidth()
      .verticalScroll(rememberScrollState())
      .padding(horizontal = spacing.s4),
    verticalArrangement = Arrangement.spacedBy(spacing.s8),
  ) {
    ScheduleProposalSummaryBox(proposal = proposal, subtitle = subtitle)
  }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ScheduleProposalSummaryBox(proposal: ScheduleProposalUi, subtitle: String) {
  val colors = oopbotColors
  val spacing = OopbotTokens.Spacing
  val badges = proposalBadges(proposal)
  Column(
    modifier = Modifier
      .fillMaxWidth()
      .clip(PROPOSAL_BOX_SHAPE)
      .background(colors.surface0)
      .padding(spacing.s12),
    verticalArrangement = Arrangement.spacedBy(spacing.s6),
  ) {
    Text(
      text = proposal.name,
      color = colors.foreground,
      fontSize = OopbotTokens.FontSize.base,
      fontWeight = FontWeight.SemiBold,
      maxLines = 2,
      overflow = TextOverflow.Ellipsis,
    )
    Text(
      text = subtitle,
      color = colors.foregroundMuted,
      fontSize = OopbotTokens.FontSize.sm,
      maxLines = 2,
      overflow = TextOverflow.Ellipsis,
    )
    if (badges.isNotEmpty()) {
      FlowRow(
        horizontalArrangement = Arrangement.spacedBy(spacing.s6),
        verticalArrangement = Arrangement.spacedBy(spacing.s6),
      ) {
        badges.forEach { badge ->
          ProposalBadge(text = badge)
        }
      }
    }
    Text(
      text = proposal.prompt,
      color = colors.foreground,
      fontSize = OopbotTokens.FontSize.sm,
    )
  }
}

@Composable
private fun proposalBadges(proposal: ScheduleProposalUi): List<String> = buildList {
  if (proposal.timezone != ZoneId.systemDefault().id) {
    add(proposal.timezone)
  }
  val targetBadgeRes = if (proposal.reuseSession) {
    R.string.chat_schedule_proposal_reuse_session
  } else {
    R.string.chat_schedule_proposal_new_chat
  }
  add(stringResource(targetBadgeRes))
  if (OverlapPolicy.fromWire(proposal.overlapPolicy) == OverlapPolicy.Queue) {
    add(stringResource(R.string.chat_schedule_proposal_overlap_queue))
  }
  if (MisfirePolicy.fromWire(proposal.misfirePolicy) == MisfirePolicy.RunOnce) {
    add(stringResource(R.string.chat_schedule_proposal_misfire_run_once))
  }
  if (proposal.maxRunSeconds != ScheduleSpec.DEFAULT_MAX_RUN_SECONDS) {
    val minutes = (proposal.maxRunSeconds / SECONDS_PER_MINUTE).coerceAtLeast(1)
    add(stringResource(R.string.chat_schedule_proposal_max_run, minutes))
  }
}

@Composable
private fun ProposalBadge(text: String) {
  val colors = oopbotColors
  Text(
    text = text,
    color = colors.foregroundMuted,
    fontSize = OopbotTokens.FontSize.meta,
    fontWeight = FontWeight.Medium,
    maxLines = 1,
    overflow = TextOverflow.Ellipsis,
    modifier = Modifier
      .clip(CircleShape)
      .background(colors.surface2)
      .padding(horizontal = OopbotTokens.Spacing.s8, vertical = OopbotTokens.Spacing.s2),
  )
}

@Composable
private fun ScheduleProposalButtons(onReject: () -> Unit, onAllow: () -> Unit) {
  Row(horizontalArrangement = Arrangement.spacedBy(OopbotTokens.Spacing.s8)) {
    PillButton(
      label = stringResource(R.string.chat_schedule_proposal_reject),
      onClick = onReject,
      modifier = Modifier.weight(1f),
      tone = PillTone.Tonal,
    )
    PillButton(
      label = stringResource(R.string.chat_schedule_proposal_allow),
      onClick = onAllow,
      modifier = Modifier.weight(1f),
      icon = R.drawable.ic_lucide_check,
    )
  }
}

private val PROPOSAL_BOX_SHAPE = RoundedCornerShape(14.dp)
